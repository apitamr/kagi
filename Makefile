# Run `make` to list the tasks.

.DEFAULT_GOAL := help
.PHONY: help dev watch up build dev-cert test lint fmt fmt-check check deny \
	snapshot screenshots icon bundle notarize dmg msi linux-check linux-build linux-package \
	licenses social www www-dev www-build www-deploy ci release downloads sandbox sandbox-down clean

# DEMO=1: sample connections (crates/kagi/src/dev/demo.rs). NO_DUCKDB=1: build without DuckDB, much faster from clean.
RUN_ENV      := $(if $(DEMO),KAGI_DEMO=1)
APP_FEATURES := $(if $(NO_DUCKDB),--no-default-features)
SNAPSHOT     := cargo run -p kagi --features snapshot --
COMPOSE      := docker compose -f scripts/sandbox/compose.yml
REPO         := apitamr/kagi
VERSION       = $(shell sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
BRANCH        = $(shell git rev-parse --abbrev-ref HEAD)
PUSHED       := git fetch -q origin && git branch -r --contains HEAD | grep -q . || { echo "push HEAD first" >&2; exit 1; }
flag          = $(if $(1),true,false)

help: ## Show this help
	@awk 'BEGIN { FS = ":.*## " } \
		/^##@/ { printf "\n\033[1m%s\033[0m\n", substr($$0, 5) } \
		/^[a-z-]+:.*## / { printf "  %-14s %s\n", $$1, $$2 }' $(MAKEFILE_LIST)

##@ Run

# Builds are signed with the dev certificate before they run, so the keychain keeps "Always Allow" (make dev-cert).
dev: ## Run the app in debug mode (DEMO=1, NO_DUCKDB=1)
	cargo build -p kagi $(APP_FEATURES)
	$(RUN_ENV) "$$(scripts/dev_app.sh target/debug/kagi)"

watch: ## Rebuild and relaunch the debug app on every save (DEMO=1, NO_DUCKDB=1)
	@command -v watchexec >/dev/null || { echo "watchexec is not installed: brew install watchexec" >&2; exit 1; }
	watchexec --restart --exts rs,toml --watch crates -- $(MAKE) dev

up: ## Run the app in release mode (DEMO=1, NO_DUCKDB=1)
	cargo build --release -p kagi $(APP_FEATURES)
	$(RUN_ENV) "$$(scripts/dev_app.sh target/release/kagi)"

build: ## Build the app optimized (NO_DUCKDB=1)
	cargo build --release -p kagi $(APP_FEATURES)

dev-cert: ## Once per Mac: the signing certificate that stops keychain prompts after rebuilds
	scripts/dev_cert.sh

##@ Check

check: fmt-check lint test ## Everything CI runs: format, clippy, tests

test: ## Run the tests (T=<filter> for a subset)
	cargo test --workspace $(T)

lint: ## Clippy, pedantic, warnings as errors
	cargo clippy --workspace --all-targets --features kagi/snapshot -- -D warnings

fmt: ## Format the code
	cargo fmt --all

fmt-check: ## Fail if the code is not formatted
	cargo fmt --all -- --check

deny: ## Check the dependencies against deny.toml (cargo install cargo-deny)
	cargo deny check licenses sources bans

snapshot: ## Render the app offscreen to target/snapshots, light and dark (SCENES="table query" STYLE=console)
	STYLE=$(STYLE) $(SNAPSHOT) --snapshot $(SCENES)

sandbox: ## Start a server of every engine with sample data (connections in target/sandbox/connections.toml)
	@mkdir -p target/sandbox/ssh
	@# A new key needs a new ssh container, which copies it in as it starts.
	@test -f target/sandbox/ssh/id_ed25519 || { \
		ssh-keygen -q -t ed25519 -N '' -C kagi-sandbox -f target/sandbox/ssh/id_ed25519 && $(COMPOSE) rm -sf ssh; }
	@scripts/sandbox/mqtt_tls.sh
	$(COMPOSE) up -d --wait \
		postgres postgis mysql mariadb sqlserver cockroach cratedb doris-fe doris-be clickhouse trino \
		elasticsearch opensearch turso mongo redis mqtt emqx nats nats-nkey nats-creds nats-tls \
		rabbitmq redpanda redpanda-sasl redpanda-tls minio ssh toxiproxy
	$(COMPOSE) up -d \
		sqlserver-seed cockroach-seed cratedb-seed doris-seed trino-seed elastic-seed turso-seed \
		redis-seed minio-seed mqtt-feed emqx-seed nats-feed rabbitmq-seed redpanda-feed redpanda-sasl-user
	scripts/sandbox/files.sh

sandbox-down: ## Stop the sandbox and drop its data
	$(COMPOSE) down -v

##@ Package

icon: ## Render the app icons to brand/icon/out (PNGs, .icns, AppIcon.icon, hicolor, .ico)
	cargo run --release -p kagi-core --example render_icon
	@command -v iconutil >/dev/null && for v in kagi kagi-dark; do \
		iconutil -c icns brand/icon/out/$$v.iconset -o brand/icon/out/$$v.icns; done || true
	rm -rf brand/icon/out/AppIcon.icon && mkdir -p brand/icon/out/AppIcon.icon/Assets
	cp brand/icon/AppIcon.icon.json brand/icon/out/AppIcon.icon/icon.json
	cp brand/icon/out/kagi-foreground.png brand/icon/out/kagi-dark-foreground.png brand/icon/out/AppIcon.icon/Assets/

bundle: icon ## Build target/release/bundle/Kagi.app (SIGN_IDENTITY="Developer ID Application: …" to ship)
	scripts/bundle.sh

notarize: ## Notarize and staple the bundle (NOTARY_PROFILE=<notarytool profile>)
	scripts/notarize.sh

dmg: ## Pack the bundle into a .dmg, signed and notarized like the bundle
	scripts/dmg.sh

msi: ## On Windows: build target/windows/kagi-<version>-x64.msi (WiX 5 on PATH)
	scripts/windows/msi.sh

linux-check: ## Run make check on Linux in Docker (ARGS="test" for other targets, JOBS=4)
	scripts/linux.sh make $(or $(ARGS),check)

linux-build: ## Build the Linux x86_64 app in Docker, to target/linux-x86_64/kagi
	PLATFORM=linux/amd64 scripts/linux.sh sh -c 'cargo build --release -p kagi && install -D /target/release/kagi target/linux-x86_64/kagi'

linux-package: ## Pack the Linux x86_64 app in Docker: tarball, PKGBUILD, .deb and AppImage
	PLATFORM=linux/amd64 scripts/linux.sh scripts/linux/package.sh

licenses: ## Write packaging/LICENSE.txt and THIRD-PARTY-LICENSES.txt (cargo-about); run when dependencies change
	scripts/licenses.sh

##@ Site

screenshots: ## Render the README's screenshots to target/screenshots and docs/screenshots
	$(SNAPSHOT) --screenshots
	cp $(addprefix target/screenshots/,$(notdir $(wildcard docs/screenshots/*.png))) docs/screenshots/

social: ## Render the GitHub social preview to target/social-preview.png
	scripts/social_preview.sh

www: ## Copy the link preview, icon and logos into www/public/assets
	scripts/www_assets.sh

www-dev: ## Run the landing page at http://localhost:3000
	cd www && npm install && npm run dev

www-build: ## Prerender the landing page to www/dist/client
	cd www && npm ci && npm run typecheck && npm run build

www-deploy: ## Build and publish the landing page to https://kagidb.com (after npx vercel login)
	cd www && npm ci && npm run typecheck && npx vercel build --prod && npx vercel deploy --prebuilt --prod

##@ Release

ci: ## Run CI on the pushed branch with more (WINDOWS=1, MACOS=1, DRIVERS=1)
	@$(PUSHED)
	gh workflow run check.yml --ref $(BRANCH) -f windows=$(call flag,$(WINDOWS)) -f macos=$(call flag,$(MACOS))
	$(if $(DRIVERS),gh workflow run drivers.yml --ref $(BRANCH))
	@echo "https://github.com/apitamr/kagi/actions"

release: ## Check, build and publish the pushed main as v<version>
	@[ "$$(gh repo view $(REPO) --json visibility -q .visibility)" = PUBLIC ] || \
		{ echo "$(REPO) is private: installed copies couldn't see its releases" >&2; exit 1; }
	@git diff --quiet HEAD || { echo "commit your changes first" >&2; exit 1; }
	@git fetch -q origin && [ "$$(git rev-parse HEAD)" = "$$(git rev-parse origin/main)" ] || \
		{ echo "HEAD isn't what's on GitHub's main" >&2; exit 1; }
	@! git ls-remote --exit-code --tags origin v$(VERSION) >/dev/null || \
		{ echo "v$(VERSION) is released already: set the next version" >&2; exit 1; }
	gh workflow run release.yml --repo $(REPO) --ref main -f publish=true
	@echo "https://github.com/$(REPO)/actions/workflows/release.yml"

downloads: ## Downloads of each release's files
	@gh api repos/$(REPO)/releases --jq '.[] | "\(.tag_name) (\(.published_at[:10])): \([.assets[].download_count] | add) in all", (.assets[] | "  \(.download_count)\t\(.name)")'

clean: ## cargo clean
	cargo clean
