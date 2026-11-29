;; Skýla -- a standalone wallpaper engine for GTK4 Wayland desktops
;;
;; SPDX-License-Identifier: MIT
;; Copyright © Josep Bigorra <jjbigorra@gmail.com>

;; The wallpaper engine's own settings language.
;;
;; A wallpaper program reads its own configuration; it does not ask a shell to
;; evaluate one for it.  A settings file is Scheme that imports this module and
;; says what the wallpaper is:
;;
;;   (use-modules (skyla config))
;;
;;   (skyla!
;;    #:paths (list "~/Pictures/Wallpapers" "/usr/share/backgrounds")
;;    #:interval 900
;;    #:shuffle? #t
;;    #:animation 'crossfade
;;    #:animation-duration 1200
;;    #:fit 'cover
;;    #:ken-burns? #f
;;    #:video? #t
;;    #:mute-video? #t)
;;
;; Every keyword has the same name and the same default the engine has, so a
;; settings file that omits one gets today's behaviour.  `#f` means "unset" for
;; a value that may be absent, and a key this page does not know is ignored
;; rather than refused.
(define-module (skyla config)
  #:export (skyla!
            skyla-settings))

;; The settings this configuration describes, as the alist the Rust side
;; decodes.  `#f` until a settings file has said anything.
(define *settings* #f)

;; A leading `~' is the user's home directory: a wallpaper collection is
;; written down by hand, and a settings file should not need a shell to expand
;; the one path everybody types.
(define (expand-path path)
  (define home (getenv "HOME"))
  (if (and (string? path)
           home
           (or (string=? path "~")
               (string-prefix? "~/" path)))
      (string-append home (substring path 1))
      path))

;; `#:paths' takes a list; a single path is accepted as a list of one, because
;; a list with one element and the element itself are the same intent.
(define (path-list paths)
  (cond ((string? paths) (list (expand-path paths)))
        ((list? paths) (map expand-path paths))
        (else '())))

;; The entry point: the wallpaper this configuration asks for.
(define* (skyla!
          #:key
          (paths '())
          (current #f)
          (interval 900)
          (shuffle? #t)
          (animation 'crossfade)
          (animation-duration 1200)
          (fit 'cover)
          (ken-burns? #f)
          (video? #t)
          (mute-video? #t)
          #:allow-other-keys)
  (set! *settings*
        (list (cons 'paths (path-list paths))
              (cons 'current (if current (expand-path current) #f))
              (cons 'interval interval)
              (cons 'shuffle? shuffle?)
              (cons 'animation animation)
              (cons 'animation-duration animation-duration)
              (cons 'fit fit)
              (cons 'ken-burns? ken-burns?)
              (cons 'video? video?)
              (cons 'mute-video? mute-video?)))
  *settings*)

;; The defaults, spelled once: a file that never calls `(skyla!)' gets exactly
;; what `(skyla!)' with no arguments gives, because that is what it asks for.
(define (default-settings)
  (skyla!))

;; What the Rust reader asks for.
(define (skyla-settings)
  (or *settings* (default-settings)))
