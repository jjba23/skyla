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
Version:        0.3.0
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
Requires:       gdk-pixbuf
Requires:       gtk4
Requires:       gtk4-layer-shell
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
cd %{name}-%{version}

# `cargo build' fetches crates.io, which an OBS build cannot reach: vendor the
# registry (the cargo_vendor service, or cargo vendor plus a .cargo/config.toml
# source replacement) and add --offline to this command and to %check.
cargo build --release --locked --bin skyla

%check
cd %{name}-%{version}

cargo test --locked

%install
cd %{name}-%{version}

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
* Sun Nov 29 2026 Josep Bigorra <jjbigorra@gmail.com> - 0.3.0
- Initial package: the wallpaper engine and the (skyla config) settings
  language, staged by scripts/install.sh
