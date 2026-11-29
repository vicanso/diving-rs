lint:
	cargo clippy --workspace --all-targets -- -D warnings

fmt:
	cargo fmt --all

test:
	cargo test --workspace

# Build the unified NSH Web frontend (wasm32 static site) and stage it into
# `crates/diving-web/dist/`. Keep pre-compressed `.br` variants (removing
# redundant `.gz` and raw copies that have a `.br` sibling) so `diving-web`
# embeds ~4.9 MB instead of ~27 MB and serves Brotli directly with zero CPU.
build-web:
	rm -rf app/.nsh/out/Diving crates/diving-web/dist \
	&& ( \
		for d in /opt/homebrew/opt/llvm/bin /usr/local/opt/llvm/bin; do \
			[ -d "$$d" ] && PATH="$$d:$$PATH"; \
		done; \
		export PATH; \
		cd app && nsh package --target web --out .nsh/out \
	) \
	&& mkdir -p crates/diving-web/dist \
	&& cp -rf app/.nsh/out/Diving/. crates/diving-web/dist/ \
	&& find crates/diving-web/dist -name .DS_Store -delete \
	&& find crates/diving-web/dist -name '*.gz' -delete \
	&& find crates/diving-web/dist -name '*.br' -exec sh -c 'for f; do rm -f "$${f%.br}"; done' _ {} +

build-lib:
	cargo build --release -p diving-core

build-bin:
	cargo build --release -p diving

build-web-bin: build-web
	cargo build --release -p diving-web

release-web: build-web-bin

release: build-bin build-web-bin

dev-app:
	cd app && nsh run --target macos

test-app:
	cd app && cargo fmt --all -- --check && cargo clippy --all-targets -- -D warnings && cargo test && nsh check && nsh test

build-app:
	cd app && nsh build

NSH_RELEASE_PROFILE_ENV = \
	CARGO_PROFILE_RELEASE_OPT_LEVEL=s \
	CARGO_PROFILE_RELEASE_LTO=true \
	CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 \
	CARGO_PROFILE_RELEASE_STRIP=true \
	CARGO_PROFILE_RELEASE_PANIC=abort

package-macos:
	cd app && $(NSH_RELEASE_PROFILE_ENV) nsh package --target macos

package-macos-universal:
	cd app && $(NSH_RELEASE_PROFILE_ENV) nsh package --target macos --arch universal

dev:
	cargo run -p diving -- redis:alpine?arch=amd64

dev-web:
	cargo watch -w crates -x 'run -p diving-web --'

dev-docker:
	cargo run -p diving -- docker://redis:alpine

dev-ci:
	CI=true cargo run -p diving -- redis:alpine?arch=amd64

udeps:
	cargo +nightly udeps

# 如果要使用需注释 profile.release 中的 strip
bloat:
	cargo bloat --release -p diving --crates

outdated:
	cargo outdated

# Publish publishable workspace crates in dependency order.
# `diving-core`, `diving-ui`, and `diving` do not bundle web assets, so no `build-web`
# or `--allow-dirty` is needed.
publish:
	cargo publish -p diving-model \
	&& sleep 15 \
	&& cargo publish -p diving-core \
	&& sleep 15 \
	&& cargo publish -p diving-app \
	&& sleep 15 \
	&& cargo publish -p diving-ui \
	&& sleep 15 \
	&& cargo publish -p diving

hooks:
	cp hooks/* .git/hooks/

define bump_version
	@if [ -n "$$(git status --porcelain)" ]; then \
		echo "Error: working tree is not clean; commit or stash changes first." >&2; \
		exit 1; \
	fi
	@NEXT=$$(python3 -c 'import re; \
		txt = open("Cargo.toml").read(); \
		m = re.search(r"^version\s*=\s*\"(\d+)\.(\d+)\.(\d+)\"", txt, re.M); \
		maj, min_, pat = map(int, m.groups()); \
		kind = "$(1)"; \
		ver = f"{maj}.{min_}.{pat+1}" if kind == "patch" else f"{maj}.{min_+1}.0" if kind == "minor" else f"{maj+1}.0.0"; \
		txt = txt[:m.start()] + f"version = \"{ver}\"" + txt[m.end():]; \
		txt = re.sub(r"^(diving-(?:model|core|app|ui)\s*=\s*\{\s*version\s*=\s*\")(\d+\.\d+\.\d+)(\")", rf"\g<1>{ver}\g<3>", txt, flags=re.M); \
		open("Cargo.toml", "w").write(txt); \
		nsh_path = "app/nsh.json"; \
		nsh_txt = open(nsh_path).read(); \
		nsh_txt = re.sub(r"^(\s*\"version\"\s*:\s*\")([^\"]+)(\")", rf"\g<1>{ver}\g<3>", nsh_txt, count=1, flags=re.M); \
		open(nsh_path, "w").write(nsh_txt); \
		app_cargo_path = "app/Cargo.toml"; \
		app_cargo_txt = open(app_cargo_path).read(); \
		app_cargo_txt = re.sub(r"^version\s*=\s*\"[^\"]+\"", f"version = \"{ver}\"", app_cargo_txt, count=1, flags=re.M); \
		open(app_cargo_path, "w").write(app_cargo_txt); \
		print(ver)') \
	&& cargo update -p diving-model -p diving-core -p diving-app -p diving-ui -p diving -p diving-web --offline >/dev/null \
	&& cargo update --manifest-path app/Cargo.toml -p nsh-app-diving -p diving-model -p diving-core -p diving-app -p diving-ui --offline >/dev/null \
	&& python3 scripts/changelog.py generate --version "$$NEXT" --output CHANGELOG.md \
	&& git add Cargo.toml Cargo.lock app/Cargo.toml app/Cargo.lock app/nsh.json CHANGELOG.md \
	&& git commit -m "chore: version $$NEXT" \
	&& git tag "v$$NEXT" \
	&& echo "Bumped to $$NEXT (tag v$$NEXT) and updated CHANGELOG.md. Run 'git push && git push --tags' to publish."
endef

.PHONY: version-patch version-minor version-major changelog lint fmt test build-web build-lib build-bin build-web-bin release-web release publish nightly hooks dev-app test-app build-app package-macos package-macos-universal

version-patch:
	$(call bump_version,patch)

version-minor:
	$(call bump_version,minor)

version-major:
	$(call bump_version,major)

changelog:
	@VER=$$(python3 -c 'import re; txt = open("Cargo.toml").read(); print(re.search(r"^version\s*=\s*\"([^\"]+)\"", txt, re.M).group(1))'); \
	python3 scripts/changelog.py generate --version "$$VER" --output CHANGELOG.md

nightly:
	@if [ -n "$$(git status --porcelain)" ]; then \
		echo "Error: working tree is not clean; commit or stash changes before make nightly." >&2; \
		exit 1; \
	fi
	git tag -f nightly HEAD
	@peeled=$$(git ls-remote --tags origin 'refs/tags/nightly^{}' | awk '{print $$1}'); \
	direct=$$(git ls-remote --tags origin 'refs/tags/nightly' | awk '{print $$1}'); \
	remote_sha="$${peeled:-$$direct}"; \
	head_sha=$$(git rev-parse HEAD); \
	if [ "$$remote_sha" = "$$head_sha" ]; then \
		git push origin :refs/tags/nightly; \
	fi
	git push -f origin refs/tags/nightly
	@echo "Triggered nightly build for $$(git rev-parse --short=7 HEAD)"
