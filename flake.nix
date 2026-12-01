{
  description = "worldsim";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
    fenix = {
      url = "github:nix-community/fenix";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = { self, nixpkgs, flake-utils, fenix }:
    flake-utils.lib.eachDefaultSystem (system:
      let
        pkgs = nixpkgs.legacyPackages.${system};
        f = fenix.packages.${system};
        # Target stdlibs are not host components; they must be merged via `combine`.
        # wasm32-unknown-unknown: the engine built for the browser.
        # wasm32-wasip1 / wasm32-wasip2: mods hosted by wasmtime.
        rustToolchain = f.combine [
          (f.stable.withComponents [
            "rustc"
            "cargo"
            "clippy"
            "rustfmt"
            "rust-src"
          ])
          f.targets.wasm32-unknown-unknown.stable.rust-std
          f.targets.wasm32-wasip1.stable.rust-std
          f.targets.wasm32-wasip2.stable.rust-std
        ];
      in
      {
        devShells.default = pkgs.mkShell {
          packages = with pkgs; [
            rustToolchain
            rust-analyzer
            wasmtime
            nodejs
          ];
        };
      });
}
