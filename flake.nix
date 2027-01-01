{
  description = "Hortus Linux Nix 开发环境与构建包（CLI 与 GTK4 + libadwaita 原生界面）";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.05";
  };

  outputs =
    { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" ];
      forAllSystems = nixpkgs.lib.genAttrs systems;
      remapRustFlags = ''
        export RUSTFLAGS="''${RUSTFLAGS:-} --remap-path-prefix=$NIX_BUILD_TOP=/hortus-build --remap-path-prefix=$PWD=/hortus"
      '';
      mkTestFontsConf =
        pkgs:
        pkgs.writeText "hortus-test-fonts.conf" ''
          <?xml version="1.0" encoding="UTF-8"?>
          <!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">
          <fontconfig>
            <cachedir prefix="xdg">fontconfig</cachedir>
            <dir>${pkgs.dejavu_fonts.minimal}</dir>
            <dir>${pkgs.noto-fonts}</dir>
            <dir>${pkgs.noto-fonts-cjk-sans}</dir>
            <dir>${pkgs.noto-fonts-color-emoji}</dir>
            <match target="pattern">
              <test qual="any" name="family"><string>sans-serif</string></test>
              <edit name="family" mode="prepend" binding="strong"><string>Noto Sans CJK SC</string></edit>
            </match>
            <match target="pattern">
              <test qual="any" name="family"><string>sans</string></test>
              <edit name="family" mode="prepend" binding="strong"><string>Noto Sans CJK SC</string></edit>
            </match>
            <match target="pattern">
              <test qual="any" name="family"><string>serif</string></test>
              <edit name="family" mode="prepend" binding="strong"><string>Noto Serif</string></edit>
            </match>
            <match target="pattern">
              <test qual="any" name="family"><string>emoji</string></test>
              <edit name="family" mode="prepend" binding="strong"><string>Noto Color Emoji</string></edit>
            </match>
          </fontconfig>
        '';
      mkPixbufLoadersHook =
        pkgs: ''
          export GDK_PIXBUF_MODULE_FILE="$TMPDIR/gdk-pixbuf-loaders.cache"
          "${pkgs.gdk-pixbuf.dev}/bin/gdk-pixbuf-query-loaders" \
            "${pkgs.gdk-pixbuf}/lib/gdk-pixbuf-2.0/2.10.0/loaders"/*.so \
            "${pkgs.librsvg}/lib/gdk-pixbuf-2.0/2.10.0/loaders"/*.so \
            "${pkgs.webp-pixbuf-loader}/lib/gdk-pixbuf-2.0/2.10.0/loaders"/*.so \
            > "$GDK_PIXBUF_MODULE_FILE"
        '';
    in
    {
      devShells = forAllSystems (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
        in
        {
          default = pkgs.mkShell {
            nativeBuildInputs = with pkgs; [
              rustc
              cargo
              clippy
              rustfmt
              pkg-config
              python3
              # 自动化 GUI 检查在私有 Xvfb 中运行，避免在真实桌面上弹窗。
              xvfb
              xvfb-run
            ];

            buildInputs = with pkgs; [
              gtk4
              libadwaita
              vte-gtk4
              pango
              cairo
              fontconfig
              glib
              librsvg
              webp-pixbuf-loader
              gsettings-desktop-schemas
              adwaita-icon-theme
              hicolor-icon-theme
            ];

            shellHook = ''
              export XDG_DATA_DIRS="${pkgs.gsettings-desktop-schemas}/share/gsettings-schemas/${pkgs.gsettings-desktop-schemas.name}:${pkgs.gtk4}/share/gsettings-schemas/${pkgs.gtk4.name}:${pkgs.adwaita-icon-theme}/share:${pkgs.hicolor-icon-theme}/share:''${XDG_DATA_DIRS:-/usr/share}"
            '';
          };
        }
      );

      packages = forAllSystems (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
        in
        {
          hortus-cli = pkgs.rustPlatform.buildRustPackage {
            pname = "hortus-cli";
            version = "1.7.1";
            src = self;

            cargoLock = {
              lockFile = ./Cargo.lock;
            };

            cargoBuildFlags = [ "-p" "hortus-cli" ];
            cargoTestFlags = [ "-p" "hortus-cli" ];

            preBuild = remapRustFlags;
            preCheck = ''
              export HOME="$TMPDIR"
              export FONTCONFIG_FILE="${mkTestFontsConf pkgs}"
            '';

            meta = with pkgs.lib; {
              description = "Hortus terminal workspace (hortus tui), read-only CLI, and MCP server";
              license = licenses.agpl3Only;
              platforms = [ "x86_64-linux" ];
              mainProgram = "hortus";
            };
          };

          hortus-linux = pkgs.rustPlatform.buildRustPackage {
            pname = "hortus-linux";
            version = "1.7.1";
            src = self;
            cargoRoot = "apps/linux";
            buildAndTestSubdir = "apps/linux";

            cargoLock = {
              lockFile = ./apps/linux/Cargo.lock;
            };

            nativeBuildInputs = with pkgs; [
              pkg-config
              wrapGAppsHook4
            ];

            buildInputs = with pkgs; [
              gtk4
              libadwaita
              vte-gtk4
              pango
              cairo
              fontconfig
              glib
              librsvg
              webp-pixbuf-loader
              gsettings-desktop-schemas
              adwaita-icon-theme
              hicolor-icon-theme
            ];

            preFixup = ''
              gappsWrapperArgs+=(
                --set-default HORTUS_KATEX_FONTS_DIR "$out/share/hortus/fonts/KaTeX"
                --set-default HORTUS_CLI_DIR "${self.packages.${system}.hortus-cli}/bin"
              )
            '';

            preBuild = remapRustFlags;
            preCheck = ''
              export HOME="$TMPDIR"
              export FONTCONFIG_FILE="${mkTestFontsConf pkgs}"
              ${mkPixbufLoadersHook pkgs}
              if [ -d "$PWD/apps/macos/Resources/Fonts/KaTeX" ]; then
                export HORTUS_KATEX_FONTS_DIR="$PWD/apps/macos/Resources/Fonts/KaTeX"
              elif [ -d "$PWD/../macos/Resources/Fonts/KaTeX" ]; then
                export HORTUS_KATEX_FONTS_DIR="$PWD/../macos/Resources/Fonts/KaTeX"
              fi
            '';

            postInstall = ''
              install -Dm644 apps/linux/data/io.github.groundgrounder.Hortus.desktop \
                "$out/share/applications/io.github.groundgrounder.Hortus.desktop"
              install -Dm644 apps/linux/data/io.github.groundgrounder.Hortus.metainfo.xml \
                "$out/share/metainfo/io.github.groundgrounder.Hortus.metainfo.xml"
              install -Dm644 apps/linux/data/icons/hicolor/scalable/apps/io.github.groundgrounder.Hortus.svg \
                "$out/share/icons/hicolor/scalable/apps/io.github.groundgrounder.Hortus.svg"
              install -Dm644 LICENSE \
                "$out/share/licenses/hortus-linux/LICENSE"
              install -Dm644 apps/linux/data/THIRD_PARTY_NOTICES.txt \
                "$out/share/licenses/hortus-linux/THIRD_PARTY_NOTICES.txt"
              install -d "$out/share/hortus/fonts/KaTeX"
              install -Dm644 apps/macos/Resources/Fonts/KaTeX/KaTeX_*.ttf \
                apps/macos/Resources/Fonts/KaTeX/OFL.txt \
                apps/macos/Resources/Fonts/KaTeX/FONT_NOTICE.txt \
                "$out/share/hortus/fonts/KaTeX/"
            '';

            meta = with pkgs.lib; {
              description = "Hortus native offline GTK4 + libadwaita Markdown app";
              license = licenses.agpl3Only;
              platforms = [ "x86_64-linux" ];
              mainProgram = "hortus-gtk";
            };
          };

          default = self.packages.${system}.hortus-linux;
        }
      );

      checks = forAllSystems (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
        in
        {
          hortus-cli = self.packages.${system}.hortus-cli;
          hortus-linux = self.packages.${system}.hortus-linux;

          workspace-checks = pkgs.rustPlatform.buildRustPackage {
            pname = "hortus-workspace-checks";
            version = "1.7.1";
            src = self;
            buildType = "debug";

            cargoLock = {
              lockFile = ./Cargo.lock;
            };

            auditable = false;
            nativeBuildInputs = with pkgs; [
              clippy
              rustfmt
            ];

            cargoBuildFlags = [ "--workspace" ];
            cargoTestFlags = [ "--workspace" ];

            preCheck = ''
              export HOME="$TMPDIR"
              export FONTCONFIG_FILE="${mkTestFontsConf pkgs}"
            '';

            postCheck = ''
              cargo fmt --all --check
              cargo clippy --workspace --all-targets --offline -- -D warnings
            '';

            installPhase = ''
              mkdir -p "$out"
            '';
          };

          linux-app-checks = pkgs.rustPlatform.buildRustPackage {
            pname = "hortus-linux-checks";
            version = "1.7.1";
            src = self;
            cargoRoot = "apps/linux";
            buildAndTestSubdir = "apps/linux";
            buildType = "debug";

            cargoLock = {
              lockFile = ./apps/linux/Cargo.lock;
            };

            auditable = false;
            nativeBuildInputs = with pkgs; [
              pkg-config
              clippy
              rustfmt
              xvfb
              xvfb-run
              dbus
              xauth
            ];

            buildInputs = with pkgs; [
              gtk4
              libadwaita
              vte-gtk4
              pango
              cairo
              fontconfig
              glib
              librsvg
              webp-pixbuf-loader
              gsettings-desktop-schemas
              adwaita-icon-theme
              hicolor-icon-theme
            ];

            preCheck = ''
              export HOME="$TMPDIR"
              export FONTCONFIG_FILE="${mkTestFontsConf pkgs}"
              ${mkPixbufLoadersHook pkgs}
              export XDG_DATA_DIRS="${pkgs.gsettings-desktop-schemas}/share/gsettings-schemas/${pkgs.gsettings-desktop-schemas.name}:${pkgs.gtk4}/share/gsettings-schemas/${pkgs.gtk4.name}:${pkgs.adwaita-icon-theme}/share:${pkgs.hicolor-icon-theme}/share:''${XDG_DATA_DIRS:-/usr/share}"
              if [ -d "$PWD/apps/macos/Resources/Fonts/KaTeX" ]; then
                export HORTUS_KATEX_FONTS_DIR="$PWD/apps/macos/Resources/Fonts/KaTeX"
              elif [ -d "$PWD/../macos/Resources/Fonts/KaTeX" ]; then
                export HORTUS_KATEX_FONTS_DIR="$PWD/../macos/Resources/Fonts/KaTeX"
              fi
            '';

            checkPhase = ''
              runHook preCheck
              pushd apps/linux
              cargo fmt --check
              cargo clippy --no-default-features --all-targets --offline -- -D warnings
              cargo clippy --features automation --all-targets --offline -- -D warnings
              cargo test --no-default-features --offline --no-run
              mkdir -p "$TMPDIR/gtk-check/config" "$TMPDIR/gtk-check/cache" "$TMPDIR/gtk-check/data"
              unset DISPLAY WAYLAND_DISPLAY XAUTHORITY
              export XDG_CONFIG_HOME="$TMPDIR/gtk-check/config"
              export XDG_CACHE_HOME="$TMPDIR/gtk-check/cache"
              export XDG_DATA_HOME="$TMPDIR/gtk-check/data"
              export HORTUS_CONFIG_DIR="$TMPDIR/gtk-check/config/hortus"
              export HORTUS_CACHE_DIR="$TMPDIR/gtk-check/cache/hortus"
              export HORTUS_DATA_DIR="$TMPDIR/gtk-check/data/hortus"
              export GDK_BACKEND=x11
              export GSK_RENDERER=cairo
              export GSETTINGS_BACKEND=memory
              export LANG=C.UTF-8
              export LC_ALL=C.UTF-8
              export NO_AT_BRIDGE=1
              export GTK_A11Y=none
              export GTK_USE_PORTAL=0
              export GIO_USE_VFS=local
              export HORTUS_VIRTUAL_SCREEN=1
              export HORTUS_REQUIRE_GTK_TESTS=1
              xvfb-run -a -s "-screen 0 1600x1000x24" \
                cargo test --features automation --offline -- --test-threads=1 --nocapture
              popd
              runHook postCheck
            '';

            installPhase = ''
              mkdir -p "$out"
            '';
          };
        }
      );
    };
}
