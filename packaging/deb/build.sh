#!/usr/bin/env bash
# Build .deb packages with Docker, one for each release: they differ in Qt.
#   packaging/deb/build.sh                  Debian 13, Ubuntu 24.04 and 26.04
#   packaging/deb/build.sh debian:13 …      only these
# The packages are written to target/deb. NOCHECK=1 skips the tests.
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")/../.."
[ $# -gt 0 ] || set -- debian:13 ubuntu:24.04 ubuntu:26.04

for base; do
  release=${base/:/} # debian13
  work=$PWD/target/deb/$release
  image=yankit-deb-build:$release
  echo "== $base"
  docker build -q --build-arg "BASE=$base" --build-arg "UID=$(id -u)" -t "$image" - < packaging/deb/Dockerfile

  # The sources as they are now, with changes that are not committed.
  rm -rf "$work/src" target/deb/*"+$release"_*.deb
  mkdir -p "$work/src" "$work/home"
  git ls-files -z --cached --others --exclude-standard | while IFS= read -r -d '' f; do
    if [ -e "$f" ]; then printf '%s\0' "$f"; fi
  done | tar -c --null -T - | tar -x -C "$work/src"
  cp -r packaging/deb/debian "$work/src/debian"
  sed -i "1s/(\([^)]*\))/(\1+$release)/" "$work/src/debian/changelog"

  # Rust and the build files stay in $work, so that the next build is quick.
  docker run --rm --init --user "$(id -u):$(id -g)" -v "$work:/build" -w /build/src \
    -e HOME=/build/home -e CARGO_TARGET_DIR=/build/target -e DEB_BUILD_OPTIONS="${NOCHECK:+nocheck}" "$image" \
    sh -ec 'rustup toolchain install stable --profile minimal >/dev/null
            rustup default stable >/dev/null 2>&1
            dpkg-buildpackage -b -us -uc
            lintian --suppress-tags bad-distribution-in-changes-file,no-manual-page ../*.changes || true'
  mv "$work"/*.deb target/deb/
  rm -f "$work"/*.changes "$work"/*.buildinfo
done
echo "== built"
ls -1 target/deb/*.deb
