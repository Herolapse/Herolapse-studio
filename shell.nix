{ pkgs ? import <nixpkgs> {} }:

let
  guiLibs = with pkgs; [
    libGL
    libxkbcommon
    wayland
    xorg.libX11
    xorg.libXcursor
    xorg.libXi
    xorg.libXrandr
  ];
in
pkgs.mkShell {
  nativeBuildInputs = with pkgs; [
    rustc
    cargo
    rustfmt
    clippy
    pkg-config
    ffmpeg
  ];

  buildInputs = guiLibs;

  LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath guiLibs;
}
