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
;;    #:fit 'cover)
;;
;; Every keyword has the same name and the same default the engine has
;; (`skyla-defaults` prints the list), so a settings file that omits one gets
;; today's behaviour.  `#f` means "unset" for a value that may be absent, and a
;; key this page does not know is ignored rather than refused -- a settings file
;; written for a newer Skýla still loads.
;;
;; What *is* checked is a value whose name is wrong: `#:animation 'crossfad` is
;; a typo, and a wallpaper that silently crossfaded anyway would hide it.  The
;; error names the key, the value it was given and the names it accepts.
;;
;; `#:preset` is the shortcut: a named set of values applied underneath the
;; keywords written next to it, so
;;
;;   (skyla! #:preset 'cinematic #:interval 300)
;;
;; is a cinematic wallpaper that changes every five minutes.
;;
;; `#:paths` and `#:current` say what the whole desktop shows, and every output
;; shows it: one collection, one rotation, the same picture on every monitor.
;; `#:wallpapers` gives an output a wallpaper of its own, by the connector the
;; compositor reports:
;;
;;   (skyla! #:paths "~/Pictures/Wallpapers"
;;           #:wallpapers '((eDP-1 . "~/Pictures/laptop.png")
;;                           (HDMI-A-1 . ((paths . ("~/Pictures/big"))
;;                                        (current . "~/Pictures/big/night.png")))))
;;
;; The laptop shows one picture, the external screen rotates through a
;; collection of its own, and an output nobody named keeps showing the shared
;; wallpaper.

(define-module (skyla config)
  #:use-module (ice-9 format)
  #:use-module (srfi srfi-1)
  #:use-module (srfi srfi-13)
  #:export (skyla!
            skyla-settings
            skyla-reset!
            skyla-preset
            skyla-presets
            skyla-defaults
            skyla-expand
            skyla-pictures
            skyla-config-dir
            skyla-env
            skyla-animations
            skyla-easings
            skyla-fits
            skyla-overlays
            skyla-caption-positions
            skyla-ken-burns-modes
            skyla-colours))

;; ---------------------------------------------------------------------------
;; What the engine knows
;; ---------------------------------------------------------------------------

(define %animations
  '(none crossfade fade
    slide-left slide-right slide-up slide-down
    zoom
    wipe-left wipe-right wipe-up wipe-down
    circle
    defocus))

(define %easings '(linear smooth ease-in ease-out expo))

(define %fits '(cover contain fill))

(define %ken-burns-modes '(none zoom pan drift))

(define %overlays '(none frame trace corners))

(define %caption-positions '(top-left top-right bottom-left bottom-right))

(define %colours
  '(white black red orange gold yellow green teal cyan sky blue purple pink
    silver grey gray slate red-orange transparent))

;; The values a settings file keeps when it says nothing: the same ones the
;; engine's own defaults have, spelled once so `skyla-defaults` can print them.
(define %defaults
  '((enabled? . #t)
    (paths . ())
    (wallpapers . ())
    (current . #f)
    (interval . 900)
    (shuffle? . #t)
    (animation . crossfade)
    (animation-duration . 1200)
    (easing . smooth)
    (fit . cover)
    (ken-burns . none)
    (ken-burns-period . 60)
    (video? . #t)
    (mute-video? . #t)
    (overlay . none)
    (overlay-colour . "#ffffff")
    (overlay-width . 3)
    (caption? . #f)
    (caption-position . bottom-left)
    (caption-size . 14)
    (fps . 0)
    (preload? . #t)))

;; A preset is a set of values applied underneath the keywords that follow it,
;; so it can never override something written out by hand.
(define %presets
  '((default . ())
    (calm . ((interval . 900)
             (animation . crossfade)
             (animation-duration . 2400)
             (easing . smooth)
             (ken-burns . zoom)
             (ken-burns-period . 90)
             (overlay . none)
             (caption? . #f)))
    (live . ((interval . 300)
             (animation . (wipe-left defocus zoom circle))
             (animation-duration . 900)
             (easing . expo)
             (ken-burns . drift)
             (ken-burns-period . 45)
             (overlay . trace)
             (overlay-colour . "#ffd166")
             (overlay-width . 3)
             (caption? . #t)
             (caption-position . bottom-left)))
    (minimal . ((interval . 1800)
                (animation . fade)
                (animation-duration . 600)
                (easing . linear)
                (ken-burns . none)
                (overlay . none)
                (caption? . #f)))
    (cinematic . ((interval . 600)
                  (animation . (crossfade zoom defocus circle))
                  (animation-duration . 2000)
                  (easing . smooth)
                  (ken-burns . pan)
                  (ken-burns-period . 120)
                  (overlay . corners)
                  (overlay-colour . "#ffffff")
                  (overlay-width . 2)
                  (caption? . #t)
                  (caption-position . bottom-right)
                  (caption-size . 16)))))

;; The settings this configuration describes, as the alist the Rust side
;; decodes.  `#f` until a settings file has said anything.
(define %settings #f)

;; A value the caller did not name.  A keyword default has to be *something*,
;; and it has to be distinguishable from every value a settings file can write,
;; so the preset can fill in what was left out.
(define %unset (list 'unset))

(define (%given? value) (not (eq? value %unset)))

;; ---------------------------------------------------------------------------
;; Errors a settings file deserves
;; ---------------------------------------------------------------------------

(define (%complain who message)
  (error (format #f "~a ~a" who message)))

(define (%names allowed)
  (string-join (map symbol->string allowed) " "))

(define (%name who value)
  (cond ((symbol? value) (string->symbol (string-downcase (symbol->string value))))
        ((string? value) (string->symbol (string-downcase value)))
        (else (%complain who (format #f "expects a name, not ~s" value)))))

;; A name, checked against the names the engine has: a typo is reported here,
;; where the file that made it can be pointed at, rather than silently using
;; the default.
(define (%checked who value allowed)
  (let ((name (%name who value)))
    (if (memq name allowed)
        name
        (%complain who (format #f "is '~a, which is not one of: ~a"
                               name (%names allowed))))))

(define (%boolean who value)
  (if (boolean? value)
      value
      (%complain who (format #f "expects #t or #f, not ~s" value))))

(define (%whole who value)
  (cond ((and (number? value) (exact? value) (integer? value) (>= value 0)) value)
        ((and (number? value) (>= value 0)) (inexact->exact (round value)))
        (else (%complain who (format #f "expects a whole number, not ~s" value)))))

(define (%real who value)
  (if (and (number? value) (>= value 0))
      value
      (%complain who (format #f "expects a positive number, not ~s" value))))

;; A leading `~' is the user's home directory: a wallpaper collection is
;; written down by hand, and a settings file should not need a shell to expand
;; the one path everybody types.
(define (skyla-expand path)
  (define home (getenv "HOME"))
  (if (and (string? path)
           home
           (or (string=? path "~")
               (string-prefix? "~/" path)))
      (string-append home (substring path 1))
      path))

(define (%paths who value)
  (define (one path)
    (if (string? path)
        (skyla-expand path)
        (%complain who (format #f "expects paths, not ~s" path))))

  (cond ((string? value) (list (one value)))
        ((list? value) (map one value))
        (else (%complain who (format #f "expects a path or a list of paths, not ~s"
                                     value)))))

(define (%current who value)
  (cond ((not value) #f)
        ((string? value) (skyla-expand value))
        ((symbol? value) (skyla-expand (symbol->string value)))
        (else (%complain who (format #f "expects a path or #f, not ~s" value)))))

;; The connector of an output, as the compositor reports it: `eDP-1`,
;; `HDMI-A-1`, `DP-2`.  A settings file writes it by hand, so it may be a symbol
;; or a string and the comparison the engine makes ignores case.
(define (%connector who value)
  (define name
    (cond ((string? value) value)
          ((symbol? value) (symbol->string value))
          (else (%complain who (format #f "expects an output name, not ~s" value)))))

  (if (string-null? (string-trim name))
      (%complain who "expects the name of an output, not an empty one")
      name))

;; What one output shows: a picture, or an alist with a `paths' and a `current'
;; of its own.  Both are normalized to the alist, so the engine reads one shape.
(define (%monitor-wallpaper who shown)
  (cond ((or (string? shown) (symbol? shown))
         (list (cons 'current (%current who shown))))
        ((and (list? shown) (not (null? shown)) (every pair? shown))
         (map (lambda (entry)
                (let ((key (car entry))
                      (value (cdr entry)))
                  (cond ((eq? key 'paths) (cons 'paths (%paths who value)))
                        ((eq? key 'current) (cons 'current (%current who value)))
                        (else (%complain who
                                         (format #f "expects paths or current, not ~a"
                                                 key))))))
              shown))
        (else (%complain who
                         (format #f "expects a picture or an alist of paths and current, not ~s"
                                 shown)))))

;; `#:wallpapers' names the outputs that do not show the shared wallpaper.  An
;; output the alist does not name keeps showing what `#:paths' and `#:current'
;; describe, which is why a second monitor is never forgotten and a file that
;; says nothing here has one picture for the whole desktop.
(define (%wallpapers who value)
  (define (entry pair)
    (if (pair? pair)
        (cons (string->symbol (%connector who (car pair)))
              (%monitor-wallpaper who (cdr pair)))
        (%complain who
                   (format #f "expects (output . wallpaper) pairs, not ~s" pair))))

  (cond ((null? value) '())
        ((not (list? value))
         (%complain who
                    (format #f "expects an alist of outputs, not ~s" value)))
        (else (map entry value))))

;; One animation, or a list of them to cycle through.
(define (%animation who value)
  (if (list? value)
      (if (null? value)
          (%complain who "expects at least one animation")
          (map (lambda (name) (%checked who name %animations)) value))
      (%checked who value %animations)))

;; A colour is written as `"#ffd166"`, `"#fc0"`, `"#ffd166cc"` or a name.  The
;; engine can read all four; the check here is that the file meant one of them.
(define (%colour who value)
  (define text
    (cond ((string? value) value)
          ((symbol? value) (symbol->string value))
          (else (%complain who (format #f "expects a colour, not ~s" value)))))

  (define digits "0123456789abcdefABCDEF")

  (define (all-hex? text)
    (string-every (lambda (character) (string-index digits character)) text))

  (define lowered (string-downcase text))

  (cond ((string-prefix? "#" text)
         (let ((body (substring text 1)))
           (if (and (memv (string-length body) '(3 6 8)) (all-hex? body))
               lowered
               (%complain who
                           (format #f "is \"~a\", which is not a colour such as \"#ffd166\""
                                   text)))))
        ((memq (string->symbol lowered) %colours) lowered)
        (else (%complain who (format #f "is \"~a\", which is not a colour name in: ~a"
                                     text (%names %colours))))))

;; ---------------------------------------------------------------------------
;; Presets
;; ---------------------------------------------------------------------------

(define (%preset-settings name)
  (let ((preset (assq name %presets)))
    (if preset
        (append (cdr preset) %defaults)
        (begin
          (%complain "preset" (format #f "is '~a, which is not one of: ~a"
                                      name (%names (skyla-presets))))
          %defaults))))

;; Only the values a preset actually names: applying the defaults as well would
;; pass every key twice, and the engine would read the second copy.
(define (%preset-overrides name)
  (let ((preset (assq name %presets)))
    (if preset (cdr preset) '())))

(define (%setting settings key)
  (let ((entry (assq key settings)))
    (if entry
        (cdr entry)
        (cdr (assq key %defaults)))))

;; What the presets are called.
(define (skyla-presets)
  (map car %presets))

;; What a preset resolves to, as the keyword arguments `apply' takes:
;;
;;   (apply skyla! (skyla-preset 'cinematic))
;;
;; `#:preset' is the shorter way to use one and still name a key or two beside
;; it, because a keyword written by hand always wins over the preset.
(define (skyla-preset name)
  (let ((overrides (%preset-overrides (%checked "preset" name (skyla-presets)))))
    (apply append
           (map (lambda (entry)
                  (list (symbol->keyword (car entry)) (cdr entry)))
                overrides))))

;; The values a settings file keeps when it says nothing.
(define (skyla-defaults)
  %defaults)

;; ---------------------------------------------------------------------------
;; The environment, in the same language
;; ---------------------------------------------------------------------------

;; `$XDG_PICTURES_DIR`, or `~/Pictures`: the collection a bare `skyla` shows.
(define (skyla-pictures)
  (or (getenv "XDG_PICTURES_DIR")
      (let ((home (getenv "HOME")))
        (and home (string-append home "/Pictures")))
      "Pictures"))

;; `$XDG_CONFIG_HOME`, or `~/.config`.
(define (skyla-config-dir)
  (or (getenv "XDG_CONFIG_HOME")
      (let ((home (getenv "HOME")))
        (and home (string-append home "/.config")))
      "."))

(define (skyla-env name default)
  (or (getenv name) default))

;; The names every name-valued key accepts, so a file can be checked by
;; reading it rather than by reading the README.
(define (skyla-animations) %animations)
(define (skyla-easings) %easings)
(define (skyla-fits) %fits)
(define (skyla-overlays) %overlays)
(define (skyla-caption-positions) %caption-positions)
(define (skyla-ken-burns-modes) %ken-burns-modes)
(define (skyla-colours) %colours)

;; ---------------------------------------------------------------------------
;; The entry point
;; ---------------------------------------------------------------------------

(define* (skyla!
          #:key
          (preset %unset)
          (enabled? %unset)
          (paths %unset)
          (wallpapers %unset)
          (current %unset)
          (interval %unset)
          (shuffle? %unset)
          (animation %unset)
          (animation-duration %unset)
          (easing %unset)
          (fit %unset)
          (ken-burns %unset)
          (ken-burns? %unset)
          (ken-burns-period %unset)
          (video? %unset)
          (mute-video? %unset)
          (overlay %unset)
          (overlay-colour %unset)
          (overlay-color %unset)
          (overlay-width %unset)
          (caption? %unset)
          (caption-position %unset)
          (caption-size %unset)
          (fps %unset)
          (preload? %unset)
          #:allow-other-keys)
  (let* ((chosen (%checked "preset" (if (%given? preset) preset 'default)
                           (skyla-presets)))
         (settings (%preset-settings chosen))
         (pick (lambda (key given)
                 (if (%given? given) given (%setting settings key))))
         ;; `#:ken-burns?` is the boolean the language started with; a mode is
         ;; the richer spelling of the same setting, and a mode wins.
         (mode (cond ((%given? ken-burns)
                      (%checked "ken-burns" ken-burns %ken-burns-modes))
                     ((%given? ken-burns?)
                      (if (%boolean "ken-burns?" ken-burns?) 'zoom 'none))
                     (else (%setting settings 'ken-burns))))
         ;; Both spellings of the colour key are the same key.
         (colour (if (%given? overlay-color) overlay-color overlay-colour))
         (interval-value (%whole "interval" (pick 'interval interval)))
         (duration (%whole "animation-duration"
                           (pick 'animation-duration animation-duration))))

    (set! %settings
          (list (cons 'enabled?
                      (%boolean "enabled?" (pick 'enabled? enabled?)))
                (cons 'paths (%paths "paths" (pick 'paths paths)))
                (cons 'wallpapers
                      (%wallpapers "wallpapers" (pick 'wallpapers wallpapers)))
                (cons 'current (%current "current" (pick 'current current)))
                (cons 'interval (min interval-value 86400))
                (cons 'shuffle? (%boolean "shuffle?" (pick 'shuffle? shuffle?)))
                (cons 'animation (%animation "animation" (pick 'animation animation)))
                (cons 'animation-duration (min duration 10000))
                (cons 'easing (%checked "easing" (pick 'easing easing) %easings))
                (cons 'fit (%checked "fit" (pick 'fit fit) %fits))
                (cons 'ken-burns mode)
                (cons 'ken-burns-period
                      (%whole "ken-burns-period"
                              (pick 'ken-burns-period ken-burns-period)))
                (cons 'video? (%boolean "video?" (pick 'video? video?)))
                (cons 'mute-video? (%boolean "mute-video?"
                                             (pick 'mute-video? mute-video?)))
                (cons 'overlay (%checked "overlay" (pick 'overlay overlay) %overlays))
                (cons 'overlay-colour (%colour "overlay-colour"
                                               (if (%given? colour)
                                                   colour
                                                   (%setting settings 'overlay-colour))))
                (cons 'overlay-width (%real "overlay-width"
                                            (pick 'overlay-width overlay-width)))
                (cons 'caption? (%boolean "caption?" (pick 'caption? caption?)))
                (cons 'caption-position
                      (%checked "caption-position"
                                (pick 'caption-position caption-position)
                                %caption-positions))
                (cons 'caption-size (%real "caption-size"
                                           (pick 'caption-size caption-size)))
                (cons 'fps (%whole "fps" (pick 'fps fps)))
                (cons 'preload? (%boolean "preload?" (pick 'preload? preload?)))))
    %settings))

;; The defaults, spelled once: a file that never calls `(skyla!)` gets exactly
;; what `(skyla!)` with no arguments gives, because that is what it asks for.
(define (default-settings)
  (skyla!))

;; What the Rust reader asks for.
(define (skyla-settings)
  (or %settings (default-settings)))

;; Forget what the last file said.  The engine calls this before reading a
;; settings file, so a save that removes the `(skyla!)` call goes back to the
;; defaults instead of keeping the previous save's wallpaper.
(define (skyla-reset!)
  (set! %settings #f)
  #f)
