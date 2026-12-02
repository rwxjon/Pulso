#!/usr/bin/env bash
# Instalador de Pulso para macOS y Linux. Se ejecuta desde el repo clonado:
#   ./scripts/install.sh [--yes] [--dry-run] [--no-soloist] [--update] [--update-soloist] [--uninstall]
# Pregunta antes de instalar cada requisito. Compatible con el bash 3.2 de macOS.
set -euo pipefail

readonly SOLOIST_CDN="https://soloist-builds.spotifycdn.com"
readonly SOLOIST_PAGE="https://developer.spotify.com/documentation/soloist/reference/downloads-and-updates"
readonly SOLOIST_KEYS="https://developer.spotify.com/dashboard/soloist"
readonly REDIRECT_URI="http://127.0.0.1:8898/callback"

ASSUME_YES=0
DRY_RUN=0
WITH_SOLOIST=1
MODE="install"
# Lo activa el propio script al relanzarse tras --update.
AFTER_UPDATE=0
TMP_DIR=""
REPO_ROOT=""
CARGO_BIN=""
SOLOIST_ASSET=""

# --- Utilidades ---------------------------------------------------------------

# Colores solo en una terminal interactiva y si NO_COLOR no está definido.
if [ -t 1 ] && [ -z "${NO_COLOR:-}" ]; then
  C_BLUE=$'\033[1;34m' C_GREEN=$'\033[1;32m' C_YELLOW=$'\033[1;33m' C_RED=$'\033[1;31m' C_OFF=$'\033[0m'
else
  C_BLUE="" C_GREEN="" C_YELLOW="" C_RED="" C_OFF=""
fi

info() { printf '%s==>%s %s\n' "$C_BLUE" "$C_OFF" "$*"; }
ok() { printf '%s ok%s %s\n' "$C_GREEN" "$C_OFF" "$*"; }
warn() { printf '%swarning:%s %s\n' "$C_YELLOW" "$C_OFF" "$*" >&2; }
die() {
  printf '%serror:%s %s\n' "$C_RED" "$C_OFF" "$*" >&2
  exit 1
}

usage() {
  cat <<'EOF'
Install Pulso from this repository (macOS and Linux).

Usage: ./scripts/install.sh [options]

Options:
  -y, --yes           Answer yes to every prompt (non-interactive)
  -n, --dry-run       Show what would be done without changing anything
      --no-soloist    Do not download Spotify Soloist
      --update        Pull the latest Pulso, rebuild it, and refresh Soloist if it expires soon
      --update-soloist
                      Only download the current Soloist build (builds expire after 90 days)
      --uninstall     Remove Pulso and the Soloist copy installed by this script
  -h, --help          Show this help
EOF
}

# Ejecuta un comando, o solo lo muestra en modo --dry-run.
run() {
  if [ "$DRY_RUN" -eq 1 ]; then
    printf '   [dry-run] %s\n' "$*"
  else
    "$@"
  fi
}

# Pide confirmación [y/N]. Lee de /dev/tty para funcionar también con stdin redirigido.
confirm() {
  local answer
  if [ "$ASSUME_YES" -eq 1 ] || [ "$DRY_RUN" -eq 1 ]; then
    return 0
  fi
  if ! { : </dev/tty; } 2>/dev/null; then
    die "Cannot ask for confirmation without a terminal. Rerun with --yes."
  fi
  printf '%s [y/N] ' "$1" >/dev/tty
  read -r answer </dev/tty || answer=""
  case "$answer" in
    y | Y | yes | YES) return 0 ;;
    *) return 1 ;;
  esac
}

have() { command -v "$1" >/dev/null 2>&1; }

# Ejecuta con sudo solo si no somos root.
as_root() {
  if [ "$(id -u)" -eq 0 ]; then
    run "$@"
  elif have sudo; then
    run sudo "$@"
  else
    die "This step needs administrator rights and sudo is not available: $*"
  fi
}

# Se invoca desde el trap EXIT de main; ShellCheck no ve esa llamada indirecta.
# shellcheck disable=SC2329
cleanup() {
  if [ -n "$TMP_DIR" ] && [ -d "$TMP_DIR" ]; then
    rm -rf "$TMP_DIR"
  fi
}

# --- Detección ----------------------------------------------------------------

detect_platform() {
  local os arch
  os="$(uname -s)"
  arch="$(uname -m)"
  case "$os" in
    Darwin)
      # Un shell bajo Rosetta informa x86_64 en un Mac Apple Silicon.
      if [ "$arch" = "x86_64" ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" = "1" ]; then
        arch="arm64"
      fi
      case "$arch" in
        arm64) SOLOIST_ASSET="soloist_release_osx_arm64.tar.gz" ;;
        x86_64) SOLOIST_ASSET="" ;;
        *) die "Unsupported Mac architecture: $arch" ;;
      esac
      ;;
    Linux)
      case "$arch" in
        x86_64 | amd64) SOLOIST_ASSET="soloist_release_x86_64.tar.gz" ;;
        aarch64 | arm64) SOLOIST_ASSET="soloist_release_arm64.tar.gz" ;;
        armv7l) SOLOIST_ASSET="soloist_release_arm32.tar.gz" ;;
        *) die "Unsupported Linux architecture: $arch" ;;
      esac
      ;;
    *) die "Unsupported system: $os. On Windows, run scripts\\install.ps1 in PowerShell." ;;
  esac
  ok "System: $os $arch"
  if [ -z "$SOLOIST_ASSET" ]; then
    warn "Spotify does not publish Soloist for Intel Macs. Pulso will build, but Spotify audio will not work."
  fi
}

locate_repo() {
  REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
  grep -q '^name = "pulso"' "$REPO_ROOT/Cargo.toml" 2>/dev/null ||
    die "Run this script from a clone of the Pulso repository."
  cd "$REPO_ROOT"
}

# cargo install deja el binario en $CARGO_INSTALL_ROOT/bin o $CARGO_HOME/bin.
locate_cargo_bin() {
  if [ -n "${CARGO_INSTALL_ROOT:-}" ]; then
    CARGO_BIN="$CARGO_INSTALL_ROOT/bin"
  else
    CARGO_BIN="${CARGO_HOME:-$HOME/.cargo}/bin"
  fi
  case ":$PATH:" in
    *":${CARGO_HOME:-$HOME/.cargo}/bin:"*) ;;
    *) export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH" ;;
  esac
}

# --- Requisitos ---------------------------------------------------------------

require_tools() {
  local tool
  for tool in curl tar uname; do
    have "$tool" || die "Missing '$tool'. Install it with your system's package manager and rerun."
  done
}

ensure_rust() {
  if have rustup && have cargo; then
    ok "Rust: $(rustup --version 2>/dev/null | head -n 1)"
    return
  fi
  if have cargo; then
    # Un cargo de la distribución ignora rust-toolchain.toml; se usa tal cual.
    warn "Using $(cargo --version) without rustup. If the build fails, install Rust from https://rustup.rs"
    return
  fi
  info "Rust is not installed. It is needed to build Pulso."
  echo "   The official installer (https://rustup.rs) installs it in ~/.cargo and adds ~/.cargo/bin to your PATH."
  confirm "Install Rust now?" || die "Rust is required. Install it from https://rustup.rs and rerun."
  if [ "$DRY_RUN" -eq 1 ]; then
    run curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs "| sh -s -- -y --profile minimal --default-toolchain none"
    return
  fi
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs -o "$TMP_DIR/rustup-init.sh"
  # La versión exacta la instala rustup al compilar, desde rust-toolchain.toml.
  sh "$TMP_DIR/rustup-init.sh" -y --profile minimal --default-toolchain none
  have cargo || die "Rust was installed but cargo is not on PATH. Open a new terminal and rerun."
  ok "Rust installed"
}

ensure_build_tools_macos() {
  if xcode-select -p >/dev/null 2>&1; then
    ok "Xcode Command Line Tools"
    return
  fi
  info "The Xcode Command Line Tools (C compiler and linker) are needed to build Pulso."
  confirm "Open the Xcode Command Line Tools installer?" || die "Install them with: xcode-select --install"
  run xcode-select --install
  [ "$DRY_RUN" -eq 1 ] || die "Finish the installation in the window that opened, then rerun this script."
}

ensure_build_tools_linux() {
  if have cc && have pkg-config && pkg-config --exists libpulse-simple 2>/dev/null; then
    ok "C compiler, pkg-config and PulseAudio headers"
    return
  fi
  local packages manager
  if have apt-get; then
    manager="apt-get"
    packages="build-essential pkg-config libpulse-dev"
  elif have dnf; then
    manager="dnf"
    packages="gcc pkgconf-pkg-config pulseaudio-libs-devel"
  elif have pacman; then
    manager="pacman"
    packages="base-devel pkgconf libpulse"
  elif have zypper; then
    manager="zypper"
    packages="gcc pkg-config libpulse-devel"
  else
    die "Install a C compiler, pkg-config and the PulseAudio development package, then rerun."
  fi
  info "Pulso needs a C compiler, pkg-config and the PulseAudio headers: $packages"
  confirm "Install them with $manager (uses sudo)?" ||
    die "Install these packages yourself and rerun: $packages"
  # Se dejan sin comillas a propósito para pasar cada paquete como argumento.
  # shellcheck disable=SC2086
  case "$manager" in
    apt-get) as_root apt-get update && as_root apt-get install -y $packages ;;
    dnf) as_root dnf install -y $packages ;;
    pacman) as_root pacman -S --needed --noconfirm $packages ;;
    zypper) as_root zypper --non-interactive install $packages ;;
  esac
}

# --- Pulso y Soloist ----------------------------------------------------------

install_pulso() {
  info "Building and installing Pulso (the first build takes a few minutes)"
  run cargo install --path "$REPO_ROOT" --locked
  [ "$DRY_RUN" -eq 1 ] || ok "Pulso installed in $CARGO_BIN"
}

pulso_path() {
  "$CARGO_BIN/pulso" paths 2>/dev/null | sed -n "s/^$1=//p"
}

# Defensa antes de cualquier rm -rf: la carpeta debe ser la de Pulso.
check_managed_dir() {
  case "$1" in
    /*/[Pp]ulso/bin) ;;
    *) die "Refusing to manage an unexpected Soloist folder: $1" ;;
  esac
}

# Tras --update solo se descarga Soloist si falta o caduca en menos de 14 días.
soloist_is_current() {
  local days
  [ "$AFTER_UPDATE" -eq 1 ] || return 1
  days="$(pulso_path soloist_days_left || true)"
  case "$days" in
    '' | *[!0-9-]*) return 1 ;;
  esac
  if [ "$days" -gt 14 ]; then
    ok "Soloist is current ($days days until it expires)"
    return 0
  fi
  return 1
}

install_soloist() {
  if [ "$WITH_SOLOIST" -eq 0 ] || [ -z "$SOLOIST_ASSET" ]; then
    return
  fi
  if [ "$DRY_RUN" -eq 0 ] && soloist_is_current; then
    return
  fi
  local dir url archive extracted exe
  if [ "$DRY_RUN" -eq 1 ]; then
    run curl --fail --location "$SOLOIST_CDN/$SOLOIST_ASSET" "→ Pulso's soloist folder (see pulso paths)"
    return
  fi
  dir="$(pulso_path soloist_dir || true)"
  [ -n "$dir" ] || die "Could not ask Pulso where to place Soloist. Is $CARGO_BIN/pulso installed?"
  check_managed_dir "$dir"
  url="$SOLOIST_CDN/$SOLOIST_ASSET"
  info "Downloading Spotify Soloist from Spotify ($url)"
  echo "   Soloist is Spotify's software, downloaded from Spotify and never bundled with Pulso."
  confirm "Download Soloist into $dir?" || {
    warn "Skipped Soloist. Download it yourself from $SOLOIST_PAGE"
    return
  }
  archive="$TMP_DIR/$SOLOIST_ASSET"
  extracted="$TMP_DIR/soloist"
  curl --proto '=https' --tlsv1.2 --fail --location --silent --show-error -o "$archive" "$url"
  mkdir -p "$extracted"
  tar -xzf "$archive" -C "$extracted"
  exe="$(find "$extracted" -type f -name soloist | head -n 1)"
  [ -n "$exe" ] || die "The Soloist archive did not contain a 'soloist' executable. See $SOLOIST_PAGE"
  chmod +x "$exe"
  # Spotify no publica checksums: como mínimo se comprueba que el binario arranca.
  "$exe" --version >/dev/null 2>&1 || die "The downloaded Soloist does not run on this system."
  # Se copia la carpeta completa para conservar los avisos de licencias que traiga.
  mkdir -p "$(dirname "$dir")"
  rm -rf "$dir.new"
  cp -R "$(dirname "$exe")" "$dir.new"
  rm -rf "$dir"
  mv "$dir.new" "$dir"
  ok "Soloist: $("$dir/soloist" --version 2>/dev/null | head -n 1)"
}

# Avisa si otro 'pulso' del PATH tapa al recién instalado.
check_path_shadow() {
  local found
  [ "$DRY_RUN" -eq 0 ] || return 0
  found="$(command -v pulso 2>/dev/null || true)"
  if [ -n "$found" ] && [ "$found" != "$CARGO_BIN/pulso" ]; then
    warn "Another pulso at $found comes first in your PATH, so 'pulso' still opens that copy."
    echo "   Remove it (rm \"$found\") or run $CARGO_BIN/pulso directly."
  fi
}

# Trae los cambios del repositorio. Devuelve 0 si hay cambios nuevos, 1 si ya está al día.
# Se llama dentro de un if, donde set -e no actúa: cada paso comprueba su error.
update_repo() {
  local upstream old new
  have git || die "git is needed to update Pulso."
  git -C "$REPO_ROOT" rev-parse --git-dir >/dev/null 2>&1 ||
    die "$REPO_ROOT is not a git clone. Clone Pulso again to update it."
  if [ -n "$(git -C "$REPO_ROOT" status --porcelain --untracked-files=no)" ]; then
    die "You have local changes in $REPO_ROOT. Commit or stash them, then rerun --update."
  fi
  upstream="$(git -C "$REPO_ROOT" rev-parse --abbrev-ref --symbolic-full-name '@{u}' 2>/dev/null)" ||
    die "This branch does not track a remote branch. Set one with: git branch --set-upstream-to=origin/main"
  info "Checking $upstream for updates"
  # fetch solo actualiza las referencias remotas; no toca tus ficheros.
  git -C "$REPO_ROOT" fetch --quiet --tags || die "Could not reach the remote repository. Check your connection."
  old="$(git -C "$REPO_ROOT" rev-parse HEAD)" || die "Could not read the current commit."
  new="$(git -C "$REPO_ROOT" rev-parse "$upstream")" || die "Could not read $upstream."
  if [ "$old" = "$new" ]; then
    ok "Pulso is up to date ($(git -C "$REPO_ROOT" describe --tags --always))"
    return 1
  fi
  git -C "$REPO_ROOT" merge-base --is-ancestor "$old" "$new" ||
    die "This branch has commits that are not in $upstream. Update it with git, then rerun the installer."
  echo "   New changes:"
  git -C "$REPO_ROOT" log --oneline --no-decorate "$old..$new" | head -n 20 | sed 's/^/     /'
  confirm "Update Pulso to $(git -C "$REPO_ROOT" describe --tags --always "$new")?" || exit 0
  run git -C "$REPO_ROOT" merge --ff-only --quiet "$upstream" || die "Could not apply the update."
  return 0
}

update() {
  local args="--after-update"
  require_tools
  if update_repo || [ ! -x "$CARGO_BIN/pulso" ]; then
    if [ "$DRY_RUN" -eq 1 ]; then
      info "Dry run: Pulso would be rebuilt with the new changes"
      return
    fi
    # Se relanza el script ya actualizado, para que aplique sus requisitos nuevos.
    [ "$ASSUME_YES" -eq 0 ] || args="$args --yes"
    [ "$WITH_SOLOIST" -eq 1 ] || args="$args --no-soloist"
    # shellcheck disable=SC2086
    exec bash "$REPO_ROOT/scripts/install.sh" $args
  fi
  detect_platform
  AFTER_UPDATE=1
  install_soloist
}

run_doctor() {
  [ "$DRY_RUN" -eq 0 ] || return 0
  info "Checking the installation (pulso doctor)"
  "$CARGO_BIN/pulso" doctor || warn "Some checks did not pass yet. The next steps below cover the usual ones."
}

next_steps() {
  if [ "$AFTER_UPDATE" -eq 1 ]; then
    echo
    echo "Pulso is updated. Restart it to use the new version."
    return
  fi
  local title="Pulso is installed. To finish setting up Spotify:"
  [ "$DRY_RUN" -eq 0 ] || title="After a real install, finish setting up Spotify:"
  cat <<EOF

$title

  1. Create your Soloist API key (Spotify Premium): $SOLOIST_KEYS
  2. Create a Spotify app at https://developer.spotify.com/dashboard and add this
     redirect URI: $REDIRECT_URI
  3. Open a new terminal and run: pulso
     Pulso asks for the app's Client ID and, in Settings (6), for the Soloist key (Shift+K).

Soloist builds expire after 90 days. Update with: ./scripts/install.sh --update-soloist
Full guide: docs/INSTALL.md
EOF
}

uninstall() {
  local dir data cache
  dir="$(pulso_path soloist_dir || true)"
  data="$(pulso_path data || true)"
  cache="$(pulso_path cache || true)"
  confirm "Remove Pulso${dir:+ and the Soloist copy in $dir}?" || exit 0
  if [ -n "$dir" ] && [ -d "$dir" ]; then
    check_managed_dir "$dir"
    run rm -rf "$dir"
  fi
  run cargo uninstall pulso
  echo
  echo "Your Spotify sign-in and settings were kept:"
  echo "  ${data:-the data folder} and ${cache:-the cache folder}"
  echo "Delete those folders to remove them. Remove Rust with: rustup self uninstall"
}

# --- Principal ----------------------------------------------------------------

main() {
  while [ $# -gt 0 ]; do
    case "$1" in
      -y | --yes) ASSUME_YES=1 ;;
      -n | --dry-run) DRY_RUN=1 ;;
      --no-soloist) WITH_SOLOIST=0 ;;
      --update) MODE="update" ;;
      --after-update) AFTER_UPDATE=1 ;;
      --update-soloist) MODE="update-soloist" ;;
      --uninstall) MODE="uninstall" ;;
      -h | --help)
        usage
        exit 0
        ;;
      *)
        usage >&2
        die "Unknown option: $1"
        ;;
    esac
    shift
  done

  TMP_DIR="$(mktemp -d)"
  trap cleanup EXIT

  locate_repo
  locate_cargo_bin
  case "$MODE" in
    uninstall)
      uninstall
      return
      ;;
    update)
      update
      return
      ;;
    update-soloist)
      detect_platform
      require_tools
      [ -x "$CARGO_BIN/pulso" ] || die "Install Pulso first: ./scripts/install.sh"
      install_soloist
      return
      ;;
  esac

  [ "$DRY_RUN" -eq 0 ] || info "Dry run: nothing will be changed"
  detect_platform
  require_tools
  ensure_rust
  case "$(uname -s)" in
    Darwin) ensure_build_tools_macos ;;
    Linux) ensure_build_tools_linux ;;
  esac
  install_pulso
  check_path_shadow
  install_soloist
  run_doctor
  next_steps
}

# Todo se ejecuta desde aquí: si la descarga del script se corta, no se ejecuta nada a medias.
# El exit en la misma línea evita que bash siga leyendo el fichero si --update lo cambia.
main "$@"; exit
