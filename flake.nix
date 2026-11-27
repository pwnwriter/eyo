{
  description = "lx — ls with previews for kitty-graphics terminals";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs =
    {
      self,
      nixpkgs,
      rust-overlay,
      flake-utils,
    }:
    flake-utils.lib.eachDefaultSystem (
      system:
      let
        pkgs = import nixpkgs {
          inherit system;
          overlays = [ rust-overlay.overlays.default ];
        };

        # Latest stable Rust, with the tooling a dev shell wants.
        toolchain = pkgs.rust-bin.stable.latest.default.override {
          extensions = [
            "rust-src"
            "rust-analyzer"
            "clippy"
            "rustfmt"
          ];
        };
        # The package builds with the minimal toolchain, so nothing in the binary
        # points at rust-src and drags the whole toolchain into the closure.
        minimal = pkgs.rust-bin.stable.latest.minimal;
        rustPlatform = pkgs.makeRustPlatform {
          cargo = minimal;
          rustc = minimal;
        };

        # Optional thumbnailers for PDFs and videos, found on PATH at runtime.
        previewers = with pkgs; [
          poppler-utils
          ffmpegthumbnailer
        ];

        manifest = (pkgs.lib.importTOML ./Cargo.toml).package;

        # `minimal` leaves out the PDF and video previewers (~330 MB of ffmpeg and
        # poppler); lx then shows icons for those files instead of thumbnails.
        build =
          {
            previewers ? [ ],
          }:
          rustPlatform.buildRustPackage {
            pname = manifest.name;
            inherit (manifest) version;
            src = pkgs.lib.fileset.toSource {
              root = ./.;
              fileset = pkgs.lib.fileset.unions [
                ./Cargo.toml
                ./Cargo.lock
                ./src
                ./skills
              ];
            };
            cargoLock.lockFile = ./Cargo.lock;
            nativeBuildInputs = [
              pkgs.makeWrapper
              pkgs.pkg-config
              pkgs.installShellFiles
              pkgs.removeReferencesTo
            ];
            buildInputs = [ pkgs.oniguruma ];
            postInstall = ''
              installShellCompletion --cmd lx \
                --bash <($out/bin/lx --completions bash) \
                --zsh <($out/bin/lx --completions zsh) \
                --fish <($out/bin/lx --completions fish)
              install -Dm644 skills/lx/SKILL.md $out/share/lx/skills/lx/SKILL.md
              remove-references-to -t ${minimal} $out/bin/lx
              ${pkgs.lib.optionalString (
                previewers != [ ]
              ) "wrapProgram $out/bin/lx --suffix PATH : ${pkgs.lib.makeBinPath previewers}"}
            '';
            meta = {
              inherit (manifest) description;
              license = pkgs.lib.licenses.mit;
              mainProgram = "lx";
            };
          };
        lx = build { inherit previewers; };
      in
      {
        packages = {
          default = lx;
          minimal = build { };
        };

        apps.default = flake-utils.lib.mkApp { drv = lx; };

        devShells.default = pkgs.mkShell {
          packages = [
            toolchain
            pkgs.cargo-nextest
            pkgs.cargo-outdated
            pkgs.cargo-watch
            pkgs.hyperfine
            pkgs.pkg-config
            pkgs.oniguruma
          ]
          ++ previewers;
          RUST_SRC_PATH = "${toolchain}/lib/rustlib/src/rust/library";
        };

        formatter = pkgs.nixfmt;
      }
    )
    // {
      overlays.default = final: _: { lx = self.packages.${final.stdenv.hostPlatform.system}.default; };

      homeModules.default = import ./nix/home-manager.nix self;
      homeManagerModules.default = self.homeModules.default;

      nixosModules.default = import ./nix/nixos.nix self;
    };
}
