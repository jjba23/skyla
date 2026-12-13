#
# spec file for package skyla
#
# Copyright (c) 2026 SUSE LLC and contributors
#
# All modifications and additions to the file contributed by third parties
# remain the property of their copyright owners, unless otherwise agreed
# upon. The license for this file, and modifications and additions to the
# file, is the same license as for the pristine package itself (unless the
# license for the pristine package is not an Open Source License, in which
# case the license is the MIT License). An "Open Source License" is a
# license that conforms to the Open Source Definition (Version 1.9)
# published by the Open Source Initiative.

# Please submit bugfixes or comments via http://bugs.opensuse.org/
#

Name:           skyla
Version:        0.7.2
Release:        0
Summary:        Wallpaper engine for Wayland, written in Rust, GTK4 and GNU Guile Scheme
License:        MIT
URL:            https://github.com/jjba23/skyla
Source0:        %{name}-%{version}.tar.gz
BuildRequires:  cargo
BuildRequires:  gcc
BuildRequires:  pkgconfig
BuildRequires:  pkgconfig(gdk-pixbuf-2.0)
BuildRequires:  pkgconfig(glib-2.0)
BuildRequires:  pkgconfig(gtk4)
BuildRequires:  pkgconfig(gtk4-layer-shell-0)
BuildRequires:  pkgconfig(guile-3.0)
BuildRequires:  rust
# The shared libraries are rpm's to name: its ELF dependency generator
# writes the soname requires, and the package that provides one is called
# libgtk-4-1 on openSUSE and gtk4 on Fedora.  The two here are the
# runtime pieces that carry no soname.
Requires:       guile
Requires:       hicolor-icon-theme
Recommends:     gstreamer-plugins-good
Recommends:     gstreamer-plugins-bad

%description
Skyla draws the background layer of a Wayland session: one layer-shell surface
per output, still images and videos, crossfades between them, a collection that
rotates on a schedule, and hotplug handling when a monitor appears.

What to show, when to change it and how to blend it is described in a GNU Guile
Scheme settings file that Skyla evaluates itself with libguile, and the command
line still overrides the file.  It is a program, not a shell plugin: no daemon,
no bus name and no snapshot behind it.  Video wallpapers are decoded through
GStreamer, which is recommended rather than required -- a still image needs
none of it.

%prep
%autosetup

%build
# rpm 4.20 and later extract into a per-package build directory and leave
# the working directory there; older versions leave it one level above.
[ -d %{name}-%{version} ] && cd %{name}-%{version} || true

# `cargo build' fetches crates.io, which an OBS build cannot reach: vendor the
# registry (the cargo_vendor service, or cargo vendor plus a .cargo/config.toml
# source replacement) and add --offline to this command and to %check.
cargo build --release --locked --bin skyla

%check
# rpm 4.20 and later extract into a per-package build directory and leave
# the working directory there; older versions leave it one level above.
[ -d %{name}-%{version} ] && cd %{name}-%{version} || true

# The tests find the source tree's scheme/ through the debug build's
# manifest directory; spell the path out for Guile as well, so the check
# does not depend on which profile the test binary was built with.
export GUILE_LOAD_PATH="$PWD/scheme${GUILE_LOAD_PATH:+:$GUILE_LOAD_PATH}"
cargo test --locked

%install
# rpm 4.20 and later extract into a per-package build directory and leave
# the working directory there; older versions leave it one level above.
[ -d %{name}-%{version} ] && cd %{name}-%{version} || true

# One installer for every recipe: scripts/install.sh stages the binary, the
# (skyla config) settings language, the documents and the licence.
scripts/install.sh --prefix /usr --destdir %{buildroot} --no-build

%files
%license %{_datadir}/licenses/%{name}/LICENSE
%{_datadir}/doc/%{name}
%{_bindir}/skyla
%dir %{_datadir}/guile
%dir %{_datadir}/guile/site
%dir %{_datadir}/guile/site/3.0
%{_datadir}/guile/site/3.0/skyla

%changelog
* Sun Dec 13 2026 Josep Bigorra <jjbigorra@gmail.com> - 0.7.2
- `#:wallpapers` gives one output a picture or a collection of its own, by connector; every output it does not name keeps the shared wallpaper, and `--wallpaper CONNECTOR=PATH` is the flag spelling.
- A resolution or scale change on an output that stays connected rebuilds the surfaces, noticed through the monitor's own geometry and invalidate signals and a slow signature check, and a rebuild carries over what each output was showing.
* Mon Dec 07 2026 Josep Bigorra <jjbigorra@gmail.com> - 0.7.1
- Pin Guix master.
* Mon Dec 07 2026 Josep Bigorra <jjbigorra@gmail.com> - 0.7.0
- The picker's thumbnails are kept on disk under $XDG_CACHE_HOME/skyla/thumbnails and warmed by the running wallpaper, so `skyla pick` opens a collection from the cache instead of decoding it again.
* Wed Dec 02 2026 Josep Bigorra <jjbigorra@gmail.com> - 0.6.2
- Builds against Guix master at ecbebf72; nothing else changed.
* Mon Nov 30 2026 Josep Bigorra <jjbigorra@gmail.com> - 0.6.0
- The picker: `skyla pick` opens the collection as a grid of thumbnails floating in the middle of the screen over a card that is barely there, and the picture you click is recorded the way `skyla set` records it.
* Mon Nov 30 2026 Josep Bigorra <jjbigorra@gmail.com> - 0.5.0
- /tmp/skyla-notes.md
* Mon Nov 30 2026 Josep Bigorra <jjbigorra@gmail.com> - 0.4.3
- The release logic is one ritual, the same in every project: `maak release' writes the copies, the notes, the commit, the tag, the push and the release on the forge.
* Sun Nov 29 2026 Josep Bigorra <jjbigorra@gmail.com> - 0.3.3
- New upstream release: the container harness builds and installs the package
  on Void Linux with xbps-src, and checks the Debian package harder
* Sun Nov 29 2026 Josep Bigorra <jjbigorra@gmail.com> - 0.3.2
- New upstream release: the packaging fixes the container runs turned up
- Find the source directory on rpm 4.20 and later, and give %check the source
  tree's scheme/ directory
- Name no libraries here: rpm's ELF generator writes the soname requires
* Sun Nov 29 2026 Josep Bigorra <jjbigorra@gmail.com> - 0.3.1
- New upstream release: packaging for six distributions
- packaging/ carries the debhelper source package, the xbps-src template, the
  PKGBUILD and this spec, and all four stage the tree scripts/install.sh
  produces
- scripts/distro-build.sh builds each recipe in its distribution's container
* Sun Nov 29 2026 Josep Bigorra <jjbigorra@gmail.com> - 0.3.0
- Initial package: the wallpaper engine and the (skyla config) settings
  language, staged by scripts/install.sh
