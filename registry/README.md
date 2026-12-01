# mesh-registry

The package registry behind `api.packages.meshlang.dev`: an axum service on
Postgres, with package tarballs in S3-compatible object storage.

The Cloudflare deployment runs `worker/index.ts` as a Worker that forwards
requests to a container built from `Dockerfile`. The service uses Postgres for
metadata, full-text search, and sessions, and the R2 bucket configured in
`wrangler.jsonc` for tarballs via its S3 API.

## Deploying

From `registry/` with Node.js 22 and Docker installed:

    npm ci
    npm run deploy

`.github/workflows/deploy-services.yml` runs on pushes to `main` and manual
dispatches. The registry deploy job runs when its changed-areas job selects
the registry.
`wrangler deploy` builds the Dockerfile and pushes it to Cloudflare's managed
registry, so the deploying machine needs Docker.

The service applies its own migrations at start-up (`sqlx::migrate!`), so there
is no separate migration step.

## Configuration

Non-secret values live in `wrangler.jsonc` under `vars`. The rest are Worker
secrets, set once per environment:

    npx wrangler secret put DATABASE_URL            # Neon connection string
    npx wrangler secret put SESSION_SECRET          # openssl rand -hex 32
    npx wrangler secret put GITHUB_CLIENT_SECRET    # GitHub OAuth app
    npx wrangler secret put STORAGE_ACCESS_KEY_ID   # R2 S3 API token
    npx wrangler secret put STORAGE_SECRET_ACCESS_KEY

`GITHUB_CLIENT_ID` and `GITHUB_CALLBACK_URL` are configured under `vars`.
Use the `/auth/callback` route registered in `src/routes/mod.rs` for the OAuth
callback. The Worker forwards the variables and secrets to the container in
`RegistryContainer`'s constructor.

R2 S3 credentials come from the Cloudflare dashboard (**R2 → API → Manage API
Tokens**); wrangler cannot mint them.

## CI deployment credentials

The workflow checks for both `CLOUDFLARE_ACCOUNT_ID` and
`CLOUDFLARE_API_TOKEN` in repository secrets. The token needs these permissions. The zone-scoped Workers Routes
permission is easy to miss: without it the script uploads and the deploy then
fails on `/zones/<id>/workers/routes`, which looks like a deploy fault rather
than a missing permission.

| Scope | Permission |
|---|---|
| Account | Workers Scripts: Edit |
| Account | Workers R2 Storage: Edit |
| Account | Cloudflare Containers: Edit |
| Zone (`meshlang.dev`) | Workers Routes: Edit |
| Zone (`meshlang.dev`) | Zone: Read |

## Local development

From `registry/`, use `npm ci` and `npm run dev` to run the Worker and build
the container locally. Put local configuration and secrets in `.dev.vars`
(git-ignored). Override the deployment storage endpoint and bucket with local
ones. The database and object store must be reachable from inside the container.

To run the Rust service directly, copy `.env.example` to `.env`, configure
a local PostgreSQL database, object store, and OAuth app, then run
`cargo run --locked` from `registry/`. This crate has its own Cargo workspace.

On a checkout that lives on exFAT, macOS writes an AppleDouble sidecar (`._*`)
beside every file, and Docker's build-context sender fails on their extended
attributes with `operation not permitted`. `.dockerignore` does not help — the
sender trips over them before the ignore rules apply. Delete them first:

    find . -name '._*' -delete
