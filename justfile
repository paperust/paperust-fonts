# paperust-fonts: bitmap fonts in the .epdfont format and the built-in fonts.
# Host recipes run inside `nix develop`; the C++ oracle runs in Docker.

# The directory that holds this checkout and the other Paperust repositories (see README.md).
siblings := env("PAPERUST_SIBLINGS", parent_directory(justfile_directory()))
cpp_dir := env("PAPYRIX_CPP", siblings / "papyrix-reader")

default:
    @just --list

# Format, lint and test.
check:
    cargo fmt --all --check
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace

test:
    cargo test --workspace

# C++ oracle in a Linux container (see tools/oracle/oracle.sh). The C++ sources are papyrix-reader
# next to this repository, or PAPYRIX_CPP.
oracle *args="fonts":
    docker build -q -t paperust-fonts-oracle -f docker/oracle.Dockerfile docker
    docker run --rm \
      -v "{{justfile_directory()}}":/work/repo \
      -v "{{cpp_dir}}":/work/papyrix-reader:ro \
      -e PAPYRIX_CPP=/work/papyrix-reader \
      paperust-fonts-oracle tools/oracle/oracle.sh {{args}}
