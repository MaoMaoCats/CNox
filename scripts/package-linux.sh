#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
binary="${1:-target/release/cnox-linux}"
out="$PWD/artifacts/linux"
version="0.1.0~alpha"
mkdir -p "$out"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
install -Dm755 "$binary" "$stage/deb/usr/bin/cnox-linux"
install -Dm644 packaging/cnox.desktop "$stage/deb/usr/share/applications/cnox.desktop"
sed 's|%h/.local/bin/cnox-linux|/usr/bin/cnox-linux|' packaging/cnox-client.service > "$stage/cnox-client.service"
install -Dm644 "$stage/cnox-client.service" "$stage/deb/usr/lib/systemd/user/cnox-client.service"
if command -v dpkg-deb >/dev/null; then
    mkdir -p "$stage/deb/DEBIAN"
    arch="$(dpkg --print-architecture)"
    glibc="$(objdump -T "$binary" | sed -nE "s/.*\(GLIBC_([0-9.]+)\).*/\1/p" | sort -V | tail -1)"
    : "${glibc:=2.34}"
    cat > "$stage/deb/DEBIAN/control" <<CONTROL
Package: cnox
Version: $version
Section: net
Priority: optional
Architecture: $arch
Maintainer: CNox maintainers
Depends: libc6 (>= $glibc), libgl1, libxkbcommon0, xdg-utils
Recommends: zenity
Description: CNox notification receiver
 Receive notifications from a self-hosted CNox server in a desktop session.
CONTROL
    dpkg-deb --root-owner-group --build "$stage/deb" "$out/cnox_${version}_${arch}.deb"
fi
if command -v rpmbuild >/dev/null; then
    mkdir -p "$stage"/rpm/{BUILD,BUILDROOT,RPMS,SOURCES,SPECS,SRPMS}
    install -m755 "$binary" "$stage/rpm/SOURCES/cnox-linux"
    install -m644 "$stage/cnox-client.service" "$stage/rpm/SOURCES/cnox-client.service"
    install -m644 packaging/cnox.desktop "$stage/rpm/SOURCES/cnox.desktop"
    cat > "$stage/rpm/SPECS/cnox.spec" <<'SPEC'
Name: cnox
Version: 0.1.0
Release: 0.1.alpha%{?dist}
Summary: CNox desktop notification receiver
License: LicenseRef-CNox
Source0: cnox-linux
Source1: cnox-client.service
Source2: cnox.desktop
Requires: xdg-utils, mesa-libGL, libxkbcommon
Recommends: zenity
%description
Receive notifications from a self-hosted CNox server in a desktop session.
%install
install -Dm755 %{SOURCE0} %{buildroot}%{_bindir}/cnox-linux
install -Dm644 %{SOURCE1} %{buildroot}%{_prefix}/lib/systemd/user/cnox-client.service
install -Dm644 %{SOURCE2} %{buildroot}%{_datadir}/applications/cnox.desktop
%files
%{_bindir}/cnox-linux
%{_prefix}/lib/systemd/user/cnox-client.service
%{_datadir}/applications/cnox.desktop
SPEC
    rpmbuild --define "_topdir $stage/rpm" --define '_enable_debug_packages 0' \
        --define 'debug_package %{nil}' -bb "$stage/rpm/SPECS/cnox.spec"
    find "$stage/rpm/RPMS" -name '*.rpm' -exec cp {} "$out/" \;
fi
