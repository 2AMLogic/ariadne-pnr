#!/usr/bin/env bash
# Package ariadne-pnr as `cargo publish` would, then build a crate outside this
# workspace against the packaged file and run it through the LEF and DEF
# readers (#233). Run it inside the repository on a clean tree.
set -euo pipefail

readonly PROG=package-check
readonly CRATE=ariadne-pnr

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET_DIR="${CARGO_TARGET_DIR:-${REPO_ROOT}/target}"
WORK=''

die() {
    printf '%s: error: %s\n' "$PROG" "$*" >&2
    exit 2
}

cleanup() {
    if [[ -n "${WORK}" ]]; then
        rm -rf "${WORK}"
    fi
}
trap cleanup EXIT

cd "${REPO_ROOT}"

pkgid="$(cargo pkgid -p "${CRATE}")"
version="${pkgid##*#}"
version="${version##*@}"
[[ "${version}" =~ ^[0-9]+(\.[0-9]+)+ ]] \
    || die "cannot read the version of ${CRATE} from '${pkgid}'"

echo "[${PROG}] packaging ${CRATE} ${version} with the verify build"
cargo package -p "${CRATE}"
crate_file="${TARGET_DIR}/package/${CRATE}-${version}.crate"
[[ -f "${crate_file}" ]] || die "no packaged file at ${crate_file}"

# The consumer lives outside the workspace and depends on the extracted
# package, which is the file the registry would hand out.
WORK="$(mktemp -d)"
tar -xzf "${crate_file}" -C "${WORK}"
mkdir -p "${WORK}/consumer/src"
cat > "${WORK}/consumer/Cargo.toml" <<EOF
[package]
name = "ariadne-pnr-consumer"
version = "0.0.0"
edition = "2021"
publish = false

[dependencies]
${CRATE} = { path = "${WORK}/${CRATE}-${version}" }
EOF
cat > "${WORK}/consumer/src/main.rs" <<'EOF'
use ariadne_pnr::{def, lef};

const TECHNOLOGY: &str = "\
VERSION 5.8 ;
UNITS
  DATABASE MICRONS 1000 ;
END UNITS
LAYER M1
  TYPE ROUTING ;
  DIRECTION VERTICAL ;
  PITCH 0.46 ;
  WIDTH 0.14 ;
  SPACING 0.07 ;
END M1
LAYER V1
  TYPE CUT ;
  WIDTH 0.026 ;
  SPACING 0.04 ;
END V1
LAYER M2
  TYPE ROUTING ;
  DIRECTION HORIZONTAL ;
  PITCH 0.68 ;
  WIDTH 0.14 ;
  SPACING 0.07 ;
END M2
VIA M1_V1_M2 DEFAULT
  LAYER M1 ;
    RECT ( -0.085 -0.085 ) ( 0.085 0.085 ) ;
  LAYER V1 ;
    RECT ( -0.013 -0.013 ) ( 0.013 0.013 ) ;
  LAYER M2 ;
    RECT ( -0.085 -0.085 ) ( 0.085 0.085 ) ;
END M1_V1_M2
SITE Unit
  CLASS CORE ;
  SYMMETRY X Y ;
  SIZE 0.46 BY 2.72 ;
END Unit
END LIBRARY
";

const CELLS: &str = "\
VERSION 5.8 ;
UNITS
  DATABASE MICRONS 1000 ;
END UNITS
MACRO Inv
  CLASS CORE ;
  FOREIGN Inv_G 0 0 N ;
  ORIGIN 0 0 ;
  SIZE 0.46 BY 2.72 ;
  SYMMETRY X Y ;
  SITE Unit ;
  PIN A
    DIRECTION INPUT ;
    USE SIGNAL ;
    PORT
      LAYER M1 ;
        RECT 0.04 1.22 0.18 1.36 ;
    END
  END A
  PIN ZN
    DIRECTION OUTPUT ;
    PORT
      LAYER M2 ;
        RECT 0.21 1.15 0.31 1.29 ;
    END
  END ZN
END Inv
END LIBRARY
";

const DESIGN: &str = "\
VERSION 5.8 ;
DESIGN top ;
UNITS DISTANCE MICRONS 1000 ;
DIEAREA ( 0 0 ) ( 4600 2720 ) ;
ROW ROW_0 Unit 0 0 N DO 10 BY 1 STEP 460 0 ;
COMPONENTS 1 ;
    - u1 Inv + PLACED ( 0 0 ) N ;
END COMPONENTS
PINS 1 ;
    - in_a + NET n_in + DIRECTION INPUT + USE SIGNAL
      + LAYER M1 ( 0 1300 ) ( 140 1440 )
      + PLACED ( 70 1370 ) N ;
END PINS
NETS 2 ;
    - n_in ( PIN in_a ) ( u1 A ) ;
    - n_out ( u1 ZN )
      + ROUTED M2 ( 260 1220 ) ( 260 2000 ) M1_V1_M2
      NEW M1 ( 260 2000 ) ( 260 2300 ) ;
END NETS
END DESIGN
";

fn main() {
    let mut technology = lef::parse(TECHNOLOGY).expect("technology LEF");
    assert_eq!(technology.scale.dbu_per_micron(), 1000);
    assert_eq!(technology.layers.len(), 3);
    assert_eq!(technology.sites[0].name, "Unit");
    assert_eq!(technology.vias.len(), 1);
    assert!(technology.macros.is_empty());

    let omitted = lef::load_cells(CELLS, &mut technology).expect("cell LEF");
    assert_eq!(technology.macros.len(), 1);
    assert!(omitted.is_empty(), "the cell file omits nothing");

    let design = def::parse(DESIGN).expect("design DEF");
    assert_eq!(design.name, "top");
    assert_eq!(design.components.len(), 1);
    assert_eq!(design.nets.len(), 2);

    let design = def::validate(DESIGN, &technology).expect("DEF against LEF");
    assert_eq!(design.components[0].model, "Inv");
    assert!(!design.nets[1].routes.is_empty(), "n_out is routed");

    println!(
        "consumer OK: layers={} macros={} components={} nets={}",
        technology.layers.len(),
        technology.macros.len(),
        design.components.len(),
        design.nets.len()
    );
}
EOF

echo "[${PROG}] building the consumer outside the workspace"
CARGO_TARGET_DIR="${TARGET_DIR}" cargo run --quiet --manifest-path "${WORK}/consumer/Cargo.toml"
echo "[${PROG}] ${CRATE} ${version}: packaged, and a consumer built on the packaged file"
