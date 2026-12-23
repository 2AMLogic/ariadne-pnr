#!/usr/bin/env python3
"""Find which OpenROAD-flow-scripts commit an image's flow directory carries.

The published image has no git metadata. This hashes the files it holds under
a few tracked directories and looks for the newest commit on a ref whose
blobs are all identical. It reads the repository's object database only; no
source file is opened or shown.

  orfs_tree_commit.py --tree EXPORTED_FLOW_DIR --repo ORFS_GIT_DIR [--ref REF]

Export the directory first, for example:

  docker run --rm IMAGE tar -C /OpenROAD-flow-scripts -cf - \\
      --exclude=./flow/platforms --exclude=./flow/designs/src flow \\
      | tar -C exported -xf -
"""

import argparse
import hashlib
import os
import subprocess
import sys

SAMPLED = (
    "flow/scripts",
    "flow/util",
    "flow/Makefile",
    "flow/settings.mk",
    "flow/designs/nangate45",
    "flow/designs/asap7",
)


def blob_hash(path):
    data = open(path, "rb").read()
    digest = hashlib.sha1()
    digest.update(b"blob %d\0" % len(data))
    digest.update(data)
    return digest.hexdigest()


def image_blobs(root):
    blobs = {}
    for sampled in SAMPLED:
        path = os.path.join(root, sampled)
        if os.path.isdir(path):
            for directory, _, files in os.walk(path):
                for name in files:
                    full = os.path.join(directory, name)
                    if not os.path.islink(full):
                        blobs[os.path.relpath(full, root)] = blob_hash(full)
        elif os.path.isfile(path):
            blobs[sampled] = blob_hash(path)
    return blobs


def git(repo, *arguments):
    return subprocess.run(
        ["git", "-C", repo, *arguments], capture_output=True, text=True, check=True
    ).stdout


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--tree", required=True)
    parser.add_argument("--repo", required=True)
    parser.add_argument("--ref", default="refs/remotes/origin/master")
    args = parser.parse_args()
    blobs = image_blobs(args.tree)
    commits = git(args.repo, "rev-list", "--first-parent", args.ref).split()
    newest = None
    for commit in commits:
        tree = {}
        for line in git(
            args.repo, "ls-tree", "-r", commit, "--", *SAMPLED
        ).splitlines():
            metadata, path = line.split("\t", 1)
            tree[path] = metadata.split()[2]
        if tree and all(tree.get(path) == value for path, value in blobs.items()):
            newest = commit
            break
    if newest is None:
        print("no commit on %s matches %d files" % (args.ref, len(blobs)))
        return 1
    print(
        "%s %s"
        % (newest, git(args.repo, "log", "-1", "--format=%cI %s", newest).strip())
    )
    print("matched %d files under %s" % (len(blobs), ", ".join(SAMPLED)))
    return 0


if __name__ == "__main__":
    sys.exit(main())
