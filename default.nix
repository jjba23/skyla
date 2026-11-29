# Skýla -- a standalone wallpaper engine for GTK4 Wayland desktops
#
# SPDX-License-Identifier: MIT
# Copyright © Josep Bigorra <jjbigorra@gmail.com>

{
  lib,
  rustPlatform,
  pkg-config,
  guile,
  gtk4,
  gtk4-layer-shell,
  gdk-pixbuf,
  wayland,
}:

rustPlatform.buildRustPackage (finalAttrs: {
  pname = "skyla";
  version = "0.3.2";

  src = lib.cleanSourceWith {
    src = ./.;
    filter =
      path: type:
      let
        base = baseNameOf (toString path);
      in
      !(builtins.elem (toString path) [ (toString ./target) ])
      && !(builtins.elem base [ "result" "dist" ".direnv" ])
      && lib.cleanSourceFilter path type;
  };

  cargoLock.lockFile = ./Cargo.lock;

  nativeBuildInputs = [ pkg-config ];
  # Guile is linked in: the wallpaper evaluates its own Scheme settings.
  buildInputs = [ guile gtk4 gtk4-layer-shell gdk-pixbuf wayland ];

  doCheck = true;

  checkPhase = ''
    runHook preCheck
    export HOME=$TMPDIR
    export XDG_RUNTIME_DIR=$TMPDIR
    cargo test --locked
    runHook postCheck
  '';

  installPhase = ''
    runHook preInstall

    install -Dm755 target/release/skyla $out/bin/skyla
    install -d $out/share/guile/site/3.0
    cp -R scheme/skyla $out/share/guile/site/3.0/skyla
    install -Dm644 README.org $out/share/doc/skyla/README.org
    install -Dm644 NEWS.org $out/share/doc/skyla/NEWS.org
    install -Dm644 LICENSE $out/share/licenses/skyla/LICENSE

    runHook postInstall
  '';

  meta = with lib; {
    description = "A standalone wallpaper engine for GTK4 Wayland desktops";
    homepage = "https://github.com/jjba23/skyla";
    license = licenses.mit;
    platforms = platforms.linux;
  };
})
