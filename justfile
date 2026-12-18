setup:
    rustup toolchain install
    command -v cargo-machete >/dev/null || cargo install --locked cargo-machete@0.9.2
    command -v typos >/dev/null || cargo install --locked typos-cli@1.51.1
    command -v taplo >/dev/null || cargo install --locked taplo-cli@0.10.0
    command -v actionlint >/dev/null || echo "Install actionlint 1.7.12 (for example: brew install actionlint)"

build:
    cargo build --release --locked

test:
    cargo test --locked

lint:
    typos
    cargo fmt --check
    taplo fmt --check
    actionlint
    sh scripts/check-comments.sh
    cargo machete
    cargo clippy --all-targets --locked -- -D warnings

check: lint test

run:
    cargo run --locked

icon:
    rsvg-convert -w 512 -h 512 assets/icon.svg -o assets/icon.png

snap out="target/snaps":
    #!/bin/sh
    set -eu
    cargo build --locked --features snap
    mkdir -p "{{out}}"
    for scene in idle favorites playing add-modal error; do
        ./target/debug/streamflow --snap "{{out}}/$scene.png" --scene "$scene" --scale 2 --settle
    done
    echo "Snapshots written to {{out}}"
