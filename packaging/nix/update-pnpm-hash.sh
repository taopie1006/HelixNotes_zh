#!/usr/bin/env bash
# Refresh the pnpm dependency hash in flake.nix. Run it whenever pnpm-lock.yaml changes,
# at the latest before tagging a release; otherwise `nix build` fails for Nix users.
# The Rust side needs nothing: the flake reads src-tauri/Cargo.lock directly.
#
# Uses a local `nix` when there is one, otherwise the nixos/nix container through Docker
# or Podman (set HELIX_CONTAINER, e.g. HELIX_CONTAINER="sudo docker", to choose).
# Only the dependency download is built, not the app: a first run takes a few minutes.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
NIX_IMAGE=docker.io/nixos/nix:2.28.3
FAKE=sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=

hash_lines=$(grep -c '^ *hash = "sha256-' flake.nix || true)
if [ "$hash_lines" != 1 ]; then
	echo "Expected exactly one 'hash = \"sha256-...\"' line in flake.nix, found $hash_lines." >&2
	exit 1
fi
current=$(sed -n 's/^ *hash = "\(sha256-[^"]*\)";.*/\1/p' flake.nix)

nix_build() {
	local args=(--extra-experimental-features 'nix-command flakes' build --no-link --print-build-logs .#default.pnpmDeps)
	if command -v nix >/dev/null; then
		nix "${args[@]}"
		return
	fi
	local container=${HELIX_CONTAINER:-}
	if [ -z "$container" ]; then
		if command -v docker >/dev/null; then container=docker
		elif command -v podman >/dev/null; then container=podman
		else
			echo "Needs nix, docker or podman." >&2
			exit 1
		fi
	fi
	# The flake only sees files tracked by git, so the mounted checkout must count as safe.
	$container run --rm -v "$PWD:/src:ro" -w /src "$NIX_IMAGE" \
		sh -c 'git config --global --add safe.directory /src && nix "$@"' sh "${args[@]}"
}

# Build with a placeholder hash; Nix then reports the real one.
# The flake is read from the working tree, so restore it whatever happens.
backup=$(mktemp)
cp flake.nix "$backup"
trap 'cp "$backup" flake.nix; rm -f "$backup"' EXIT
sed -i "s|hash = \"$current\";|hash = \"$FAKE\";|" flake.nix

log=$(nix_build 2>&1 || true)
got=$(printf '%s\n' "$log" | sed -n 's/^ *got: *\(sha256-[A-Za-z0-9+/=]*\).*/\1/p' | tail -1)
if [ -z "$got" ]; then
	printf '%s\n' "$log" | tail -30 >&2
	echo "Could not read the new hash from the build output above; flake.nix is unchanged." >&2
	exit 1
fi

cp "$backup" flake.nix
rm -f "$backup"
trap - EXIT
if [ "$got" = "$current" ]; then
	echo "pnpm hash is already current: $current"
else
	sed -i "s|hash = \"$current\";|hash = \"$got\";|" flake.nix
	echo "pnpm hash updated: $current -> $got"
	echo "Commit flake.nix with the release."
fi
