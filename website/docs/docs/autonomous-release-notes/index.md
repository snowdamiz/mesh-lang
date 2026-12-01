---
title: Autonomous Clustering Release Notes
description: Capabilities, compatibility, and certification status for Mesh autonomous clusters
---

# Autonomous Clustering Release Notes

## Mesh 14 autonomous-cluster candidate

Mesh 14 adds local scheduler elasticity, adaptive routing, durable replicated continuity, an embedded controller quorum, desired-capacity reconciliation, Process and Docker drivers, graceful drain, and authenticated operator controls.

The PostgreSQL Todo deployment is the reference application for the [local Docker release proof](/docs/distributed-proof/).

Autonomous mode requires explicit `[cluster]` policy. Upgrading a manual cluster neither grants provider authority nor enables destructive scaling. Worker autoscaling never changes the fixed controller voter set.

## Capability and compatibility timeline

| Stage | Protocol and storage contract | Default behavior |
| --- | --- | --- |
| Mesh 14.0 | Protocol-two sessions and version-two continuity ship; protocol one remains a manual data-peer decoder | Manual mode remains unchanged; autonomous mode requires explicit manifest policy and credentials |
| Mesh 14.x compatibility window | Mixed data peers are accepted only with autonomous features disabled; all controllers and eligible workers must advertise required capabilities before activation | Operators roll identity, transport, continuity, admission, routing, then capacity gates |
| Future deprecation release | Protocol-one removal may be announced after fleet evidence shows the decoder is unused | No removal occurs without separate release notes and a downgrade/export procedure |

Follow the [rollback procedure](/docs/cluster-migration/#rollback) and retain version-two continuity and consensus state.

## Certification status {#release-gates}

The candidate has been tested with Docker and PostgreSQL. General availability
requires a full 24-hour continuity soak. Before scaling in production, certify
your driver in staging and validate your network and workload.
See [driver certification](/docs/capacity-drivers/#certification-checklist).

## Security changes

Autonomous peers require mutually authenticated TLS and signed cluster-scoped identity claims. Operator and driver controls have separate keys, replay bounds, rate limits, audit records, and redaction. Autonomous cluster-cookie generations and operator HMAC keys require at least 32 characters each. [Status schema 6](/docs/cluster-operations/#start-with-read-only-state) exposes rollout and saturation blockers, including negotiated protocol, capabilities, enablement, disabled reason, and bounded runtime telemetry. [Credential rotation](/docs/cluster-operations/#credential-lifecycle-and-rolling-rotation) supports overlapping trust generations.

## Related guides

- [Autonomous Clusters](/docs/autonomous-clusters/)
- [Cluster Operations](/docs/cluster-operations/)
- [Capacity Drivers](/docs/capacity-drivers/)
- [Cluster Migration](/docs/cluster-migration/)
- [Distributed Proof](/docs/distributed-proof/)
