;; Skýla -- a standalone wallpaper engine for GTK4 Wayland desktops
;;
;; SPDX-License-Identifier: MIT

(use-modules (guix packages)
             (gnu)
             (gnu packages)
             (gnu packages freedesktop)
             (gnu packages gtk)
             (gnu packages guile)
             (gnu packages pkg-config)
             (gnu packages rust)
             (gnu packages commencement))

(packages->manifest
 (list (list rust "out")
       (list rust "cargo")
       (list rust "tools")
       (list rust "rust-src")
       gcc-toolchain
       pkg-config
       guile
       gtk
       gtk4-layer-shell
       gdk-pixbuf
       wayland
       coreutils
       util-linux))
