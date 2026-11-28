# mural -- a wallpaper engine for GTK4 Wayland desktops
#
# SPDX-License-Identifier: MIT
# Copyright © Josep Bigorra <jjbigorra@gmail.com>

{
  lib,
  rustPlatform,
  pkg-config,
  gtk4,
  gtk4-layer-shell,
  gdk-pixbuf,
  wayland,
}:

rustPlatform.buildRustPackage (finalAttrs: {
  pname = "mural";
  version = "0.1.0";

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
  buildInputs = [ gtk4 gtk4-layer-shell gdk-pixbuf wayland ];

  doCheck = true;

  checkPhase = ''
    runHook preCheck
    export HOME=$TMPDIR
    export XDG_RUNTIME_DIR=$TMPDIR
    cargo test --locked
    runHook postCheck
  '';

  meta = with lib; {
    description = "A standalone wallpaper engine for GTK4 Wayland desktops";
    homepage = "https://github.com/jjba23/mural";
    license = licenses.mit;
    platforms = platforms.linux;
  };
})
