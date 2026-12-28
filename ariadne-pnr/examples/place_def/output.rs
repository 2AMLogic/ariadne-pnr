//! Stage the whole output set before replacing any destination.

use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub(super) fn write_all(outputs: &[(&Path, String)]) -> Result<(), String> {
    OutputBatch::stage(outputs)?.publish()
}

struct OutputBatch {
    // Drop the staged files and backups before removing their directories.
    outputs: Vec<StagedOutput>,
    directories: HashMap<PathBuf, StagingDirectory>,
}

impl OutputBatch {
    fn stage(outputs: &[(&Path, String)]) -> Result<Self, String> {
        let mut paths = Vec::with_capacity(outputs.len());
        for (requested, _) in outputs {
            let path = destination(requested).map_err(|error| cannot_write(requested, error))?;
            if paths.contains(&path) {
                return Err(duplicate(&path));
            }
            paths.push(path);
        }

        let mut batch = Self {
            outputs: Vec::with_capacity(outputs.len()),
            directories: HashMap::new(),
        };
        for path in &paths {
            let parent = path.parent().expect("destination has a parent");
            if let Entry::Vacant(entry) = batch.directories.entry(parent.to_owned()) {
                let directory =
                    StagingDirectory::create(parent).map_err(|error| cannot_write(path, error))?;
                entry.insert(directory);
            }
        }

        let previous = paths
            .iter()
            .map(|path| existing_file(path).map_err(|error| cannot_write(path, error)))
            .collect::<Result<Vec<_>, _>>()?;
        #[cfg(unix)]
        {
            use std::collections::HashSet;
            use std::os::unix::fs::MetadataExt;

            let mut files = HashSet::new();
            for (path, metadata) in paths.iter().zip(&previous) {
                if let Some(metadata) = metadata {
                    if !files.insert((metadata.dev(), metadata.ino())) {
                        return Err(duplicate(path));
                    }
                }
            }
        }

        for (index, ((path, (_, text)), metadata)) in
            paths.into_iter().zip(outputs).zip(previous).enumerate()
        {
            let directory = &batch.directories[path.parent().expect("destination has a parent")];
            let output = StagedOutput::write(&path, &directory.0, index, text, metadata)
                .map_err(|error| cannot_write(&path, error))?;
            batch.outputs.push(output);
        }
        Ok(batch)
    }

    fn publish(mut self) -> Result<(), String> {
        for index in 0..self.outputs.len() {
            let output = &self.outputs[index];
            if let Err(error) = output.publish() {
                let mut message = cannot_write(&output.path, error);
                for published in self.outputs[..index].iter_mut().rev() {
                    if let Err(error) = published.restore() {
                        message.push_str(&format!(
                            "\ncannot restore {}: {error}",
                            published.path.display()
                        ));
                        if let Some(backup) = published.backup.take() {
                            message.push_str(&format!(" (backup kept at {})", backup.display()));
                        }
                    }
                }
                return Err(message);
            }
        }
        Ok(())
    }
}

fn destination(path: &Path) -> io::Result<PathBuf> {
    // Follow existing symlinks as a direct write would. For a new file,
    // canonicalize its parent to resolve relative paths and directory aliases.
    match fs::canonicalize(path) {
        Ok(path) if path.file_name().is_some() => Ok(path),
        Ok(_) => Err(io::Error::other("destination must name a file")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let name = path.file_name().ok_or(error)?;
            let parent = path.parent().expect("file name has a parent");
            let parent = if parent.as_os_str().is_empty() {
                Path::new(".")
            } else {
                parent
            };
            Ok(fs::canonicalize(parent)?.join(name))
        }
        Err(error) => Err(error),
    }
}

fn existing_file(path: &Path) -> io::Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => Ok(Some(metadata)),
        Ok(_) => Err(io::Error::other("destination must be a regular file")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

struct StagingDirectory(PathBuf);

impl StagingDirectory {
    fn create(parent: &Path) -> io::Result<Self> {
        // Exclusive creation prevents another place_def run from publishing
        // into this directory while the batch is staging or rolling back.
        let path = parent.join(".place-def-staging");
        #[cfg(unix)]
        let created = {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(&path)
        };
        #[cfg(not(unix))]
        let created = fs::create_dir(&path);
        created.map_err(|error| {
            io::Error::new(
                error.kind(),
                format!(
                    "cannot create staging directory {}: {error}",
                    path.display()
                ),
            )
        })?;
        Ok(Self(path))
    }
}

impl Drop for StagingDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}

struct StagedOutput {
    path: PathBuf,
    staged: PathBuf,
    backup: Option<PathBuf>,
}

impl StagedOutput {
    fn write(
        path: &Path,
        directory: &Path,
        index: usize,
        text: &str,
        previous: Option<Metadata>,
    ) -> io::Result<Self> {
        let mut output = Self {
            path: path.to_owned(),
            staged: directory.join(format!("{index}.new")),
            backup: None,
        };
        let mut file = File::create_new(&output.staged)?;
        file.write_all(text.as_bytes())?;
        if let Some(metadata) = previous {
            OpenOptions::new().write(true).open(path)?;
            file.set_permissions(metadata.permissions())?;
            let backup = directory.join(format!("{index}.old"));
            fs::hard_link(path, &backup)?;
            output.backup = Some(backup);
        }
        file.sync_all()?;
        Ok(output)
    }

    fn publish(&self) -> io::Result<()> {
        if self.backup.is_some() {
            fs::rename(&self.staged, &self.path)
        } else {
            // Install a new file without replacing anything that appeared
            // after validation.
            fs::hard_link(&self.staged, &self.path)
        }
    }

    fn restore(&self) -> io::Result<()> {
        if let Some(backup) = &self.backup {
            fs::rename(backup, &self.path)
        } else {
            fs::remove_file(&self.path)
        }
    }
}

impl Drop for StagedOutput {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.staged);
        if let Some(backup) = &self.backup {
            let _ = fs::remove_file(backup);
        }
    }
}

fn duplicate(path: &Path) -> String {
    format!("output paths must be distinct: {}", path.display())
}

fn cannot_write(path: &Path, error: io::Error) -> String {
    format!("cannot write {}: {error}", path.display())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::scratch;

    #[test]
    fn publication_failure_restores_replacements_and_removes_new_files() {
        let directory = scratch("publish");
        let placed = directory.join("placed.def");
        let global = directory.join("global.def");
        let report = directory.join("report.json");
        fs::write(&placed, "previous DEF").unwrap();
        let batch = OutputBatch::stage(&[
            (&placed, "new DEF".to_owned()),
            (&global, "new global DEF".to_owned()),
            (&report, "new report".to_owned()),
        ])
        .unwrap();

        // Simulate a new entry appearing after the destinations were checked.
        fs::write(&report, "another result").unwrap();
        assert!(batch.publish().unwrap_err().contains("report.json"));
        assert_eq!(fs::read_to_string(placed).unwrap(), "previous DEF");
        assert!(!global.exists());
        assert_eq!(fs::read_to_string(report).unwrap(), "another result");
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 2);
        fs::remove_dir_all(directory).unwrap();
    }
}
