;; Skýla -- a standalone wallpaper engine for GTK4 Wayland desktops
;;
;; SPDX-License-Identifier: MIT
;; Copyright © Josep Bigorra <jjbigorra@gmail.com>

(use-modules (guix packages)
             (guix gexp)
             (guix git-download)
             (guix import crate)
             (guix build-system cargo)
             ((guix licenses)
              #:prefix license:)
             (gnu packages freedesktop)
             (gnu packages gtk)
             (gnu packages guile)
             (gnu packages pkg-config))

(define %source-dir
  (dirname (current-filename)))

(define-public skyla
  (package
    (name "skyla")
    (version "0.4.2")
    (source
     (local-file %source-dir
                 #:recursive? #t
                 #:select? (git-predicate %source-dir)))
    (build-system cargo-build-system)
    (arguments
     '(#:cargo-package-crates '()
       #:install-source? #f
       #:tests? #t
       #:phases
       (modify-phases %standard-phases
         (replace 'check
           (lambda* (#:key tests? #:allow-other-keys)
             (when tests?
               (setenv "HOME" (getcwd))
               (setenv "XDG_RUNTIME_DIR" (getcwd))
               (invoke "cargo" "test" "--locked"))))
         (replace 'install
           (lambda* (#:key outputs #:allow-other-keys)
             (let ((out (assoc-ref outputs "out")))
               (install-file "target/release/skyla"
                             (string-append out "/bin"))
               (copy-recursively "scheme/skyla"
                                 (string-append out
                                                "/share/guile/site/3.0/skyla"))
               (install-file "README.org"
                             (string-append out "/share/doc/skyla"))
               (install-file "NEWS.org"
                             (string-append out "/share/doc/skyla"))
               (install-file "LICENSE"
                             (string-append out "/share/licenses/skyla"))))))))
    (native-inputs (list pkg-config))
    (inputs
     (append
      (cargo-inputs-from-lockfile "Cargo.lock")
      (list guile gtk gtk4-layer-shell gdk-pixbuf wayland)))
    (home-page "https://github.com/jjba23/skyla")
    (synopsis "Standalone wallpaper engine for GTK4 Wayland desktops")
    (description
     "Skýla owns the background layer: one layer-shell surface per output,
images and videos, crossfades, a rotated collection and hotplug handling.  It
reads its own Scheme settings with libguile, so a session can start it without
a shell to evaluate a configuration for it, and the command line still
overrides the file.")
    (license license:expat)))

skyla
