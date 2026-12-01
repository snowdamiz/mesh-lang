---
title: Capacity Drivers
description: Provision process and Docker capacity through Mesh's fenced driver contract
---

# Capacity Drivers

A capacity driver reconciles Mesh's desired worker count with the provider. The fenced controller leader invokes it to validate configuration, observe capacity, ensure nodes, begin drain, terminate nodes, and look up operations.

Every mutation is idempotent and carries the cluster ID, operation ID, control term, desired revision, immutable template revision, and deadline. After a timeout, observe by these identities before retrying.

## Shared requirements

- Never interpolate a manifest value into a shell command.
- Restrict observation, adoption, and deletion to the configured cluster and pool. Adopt only exact template and identity-label matches.
- Look up existing results for repeated operation IDs. Classify outcomes as retryable, permanent, pending, succeeded, or unknown.
- Keep provider calls off transport and scheduler critical paths. Bound concurrency, queues, retries, response sizes, and deadlines.
- Read credentials from named environment variables or protected channels. Redact environment values, tokens, cookies, database URLs, and provider payload secrets.

## Process driver

For one-host development or protocol tests, the Process driver starts an argv array in the specified working directory. It does not prove container isolation or multi-host elasticity.

```toml
[cluster.capacity]
driver = "process"

[cluster.capacity.process]
command = ["./output"]
working_directory = "."
```

## Docker driver

The Docker driver manages labeled worker containers from an immutable image. Only the driver may access Docker Engine in the proof. Never give application workers the Docker socket.

```toml
[cluster.capacity]
driver = "docker"

[cluster.capacity.docker]
image = "registry.example.com/app@sha256:..."
pool = "workers"
template_revision = "release-42"
network = "app-private"
env = ["PORT=8080"]
```

Every worker receives each `env` entry as a literal `NAME=value`. Mesh rejects entries without `=`. To pass secrets such as `DATABASE_URL`, list variable names in the controller's comma-separated `MESH_CAPACITY_WORKER_ENV_ALLOWLIST`. Only set variables pass through, with their controller values. The driver overrides `MESH_ROLES` from either source with the managed roles.

```bash
MESH_CAPACITY_WORKER_ENV_ALLOWLIST=DATABASE_URL
```

Managed containers carry cluster, managed, pool, template, operation, term, and desired-revision labels. If a create response is lost, find the exact labeled container. Deleting an absent container succeeds. Never adopt or delete a container with a mismatched cluster, pool, or template.

An unrestricted Docker socket grants host-root-equivalent authority. Use the dedicated mTLS driver service or a narrowly constrained socket proxy. Rotate driver credentials independently of application nodes using [overlapping CA roots and request keys](/docs/cluster-operations/#credential-lifecycle-and-rolling-rotation) in `MESH_DOCKER_DRIVER_CA_DER_B64` and `MESH_DOCKER_DRIVER_SHARED_KEY`.

The socket-bearing service also requires two local policy values:

```bash
MESH_DOCKER_DRIVER_ALLOWED_NETWORK=app-private
MESH_DOCKER_DRIVER_ALLOWED_ENV_NAMES=DATABASE_URL,PORT,MESH_ROLES
```

The service requires the configured network and exact sorted set of environment names on every authenticated request. It rejects trust on first use. mTLS and HMAC authenticate values; `Debug` never prints them. Restrict driver keys to authorized controllers and authorize application secrets at their source.

## External driver service

To keep provider credentials out of controllers, use an external service over mutually authenticated TLS. The channel verifies controller identity and bounded signed requests, rejects replay, and enforces a separate control budget. The operation contract is unchanged.

## Certification checklist

Production driver certification requires tests for validation, credential redaction, exact-label adoption, create-response loss, timeouts, partial success, orphans, absent resources, leader failover, retry bounds, and destructive-call authorization.

The [Docker release proof](/docs/distributed-proof/) (`meshc proof docker-autoscaling`) certifies the Docker driver path. Retain staging certification for your own driver before active provider scaling.
