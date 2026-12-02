pub struct ProjectLimits do
  bytes_per_second :: Int
  burst_bytes :: Int
  daily_bytes :: Int
end

pub struct QuotaConfig do
  projects :: Map<Int, ProjectLimits>
  reply_timeout_ms :: Int
end

pub struct UsageSnapshot do
  # Whole UTC days since the Unix epoch. Startup enforcement seed read from
  # Postgres, in billable bytes; it is not an immutable billing receipt.
  utc_day :: Int
  bytes_by_project :: Map<Int, Int>
end

pub struct QuotaTime do
  unix_ms :: Int
  monotonic_ns :: Int
end

pub type QuotaDecision do
  Admitted
  RateLimited(retry_after_seconds :: Int)
  DailyQuotaExceeded(retry_after_seconds :: Int)
end deriving(Eq, Debug)

pub type QuotaError do
  InvalidByteCount
  UnknownProject
  QuotaUnavailable
end deriving(Eq, Debug)

# Admission reserves the caller's byte count against both limits. The
# authenticated caller supplies the project's metered (scrubbed) bytes,
# not the compressed request size. A reservation is a conservative node-local
# enforcement charge, NOT a durable acceptance or a revenue ledger entry.
pub interface IngestQuota do
  fn admit(self, project_id :: Int, bytes :: Int) -> QuotaDecision!QuotaError
end

pub struct ActorIngestQuota do
  projects :: Map<Int, Pid>
  reply_timeout_ms :: Int
end

pub struct ProjectState do
  # One byte of credit is represented by 10^9 units to retain fractional refill.
  credit :: Int
  monotonic_ns :: Int
  utc_day :: Int
  used_bytes :: Int
end

struct ProjectPolicy do
  limits :: ProjectLimits
  clock :: Fun() -> QuotaTime
  timeout_ns :: Int
end

service ProjectQuota do
  fn init(policy :: ProjectPolicy, state :: ProjectState) -> (ProjectPolicy, ProjectState) do
    (policy, state)
  end

  call Admit(bytes :: Int, started_ns :: Int) :: QuotaDecision!QuotaError do |current|
    let (policy, state) = current
    if expired(started_ns, policy.timeout_ns) do
      (current, Err(QuotaUnavailable))
    else
      let now = policy.clock()
      if expired(started_ns, policy.timeout_ns)
        || !valid_assess_domain(policy.limits, state, now, bytes) do
        (current, Err(QuotaUnavailable))
      else
        let (next, decision) = assess(policy.limits, state, now, bytes)
        ((policy, next), Ok(decision))
      end
    end
  end
end

fn nanos_per_second() -> Int = 1_000_000_000

fn millis_per_day() -> Int = 86_400_000

fn max_int() -> Int = 9_223_372_036_854_775_807

pub fn utc_day(unix_ms :: Int) -> Int = unix_ms / millis_per_day()

pub fn start_ingest_quota(config :: QuotaConfig,
  snapshot :: Option<UsageSnapshot>) -> ActorIngestQuota!String do
  start_ingest_quota_with_clock(config,
    snapshot,
    fn() do
      QuotaTime {
        unix_ms: DateTime.to_unix_ms(DateTime.utc_now()),
        monotonic_ns: Monotonic.now_nanos()
      }
    end)
end

# The configured projects are the node's quota actors for the lifetime of the instance.
# The startup snapshot supplies cumulative bytes for the current UTC day.
# A missing usage entry starts at zero. An older snapshot is ignored.
pub fn start_ingest_quota_with_clock(config :: QuotaConfig,
  snapshot :: Option<UsageSnapshot>,
  clock :: Fun() -> QuotaTime) -> ActorIngestQuota!String do
  if !valid_reply_timeout(config.reply_timeout_ms) do
    return Err("invalid quota reply timeout")
  end
  let now = clock()
  if !valid_quota_time(now.unix_ms, now.monotonic_ns) do
    return Err("invalid quota clock")
  end
  let day = utc_day(now.unix_ms)
  let usage = case snapshot do
    None -> Map.new()
    Some(loaded) ->
      if loaded.utc_day < 0 || loaded.utc_day > day do
        return Err("invalid usage snapshot day")
      end
      if loaded.utc_day == day do
        loaded.bytes_by_project
      else
        Map.new()
      end
  end
  for {id, limits} in config.projects do
    if !valid_project_limits(limits.bytes_per_second, limits.burst_bytes, limits.daily_bytes) do
      return Err("invalid quota limits for project #{id}")
    end
    if Map.has_key(usage, id) && Map.get(usage, id) < 0 do
      return Err("negative usage for project #{id}")
    end
  end
  let actors = for {id, limits} in config.projects do
    let used = if Map.has_key(usage, id) do
      Map.get(usage, id)
    else
      0
    end
    let state = ProjectState {
      credit: limits.burst_bytes * nanos_per_second(),
      monotonic_ns: now.monotonic_ns,
      utc_day: day,
      used_bytes: used
    }
    let policy = ProjectPolicy {
      limits: limits,
      clock: clock,
      timeout_ns: config.reply_timeout_ms * 1_000_000
    }
    (id, ProjectQuota.start(policy, state))
  end
  Ok(ActorIngestQuota {
    projects: Map.from_list(actors),
    reply_timeout_ms: config.reply_timeout_ms
  })
end

impl IngestQuota for ActorIngestQuota do
  fn admit(self, project_id :: Int, bytes :: Int) -> QuotaDecision!QuotaError do
    if bytes < 0 do
      return Err(InvalidByteCount)
    end
    if !Map.has_key(self.projects, project_id) do
      return Err(UnknownProject)
    end
    let project = Map.get(self.projects, project_id)
    let started_ns = Monotonic.now_nanos()
    let timeout_ms = self.reply_timeout_ms
    # This is a request-scoped async call, not a durable background job.
    # It contains a Mesh service panic if the project's bounded mailbox is full.
    let reply = Job.async(fn -> ProjectQuota.admit(project, bytes, started_ns) end)
    case Job.await_timeout(reply, timeout_ms) do
      Ok(result) -> result
      Err(_) -> Err(QuotaUnavailable)
    end
  end
end

fn expired(started_ns :: Int, timeout_ns :: Int) -> Bool do
  Monotonic.now_nanos() - started_ns >= timeout_ns
end

# Validate before multiplying milliseconds into nanoseconds.
pub fn valid_reply_timeout(timeout_ms :: Int) -> Bool do
  timeout_ms > 0 && timeout_ms <= max_int() / 1_000_000
end

pub fn valid_project_limits(rate :: Int, burst :: Int, daily :: Int) -> Bool do
  rate > 0 && burst > 0 && burst <= max_int() / nanos_per_second() && daily >= 0
end

# Leave room for the next UTC midnight in the signed Int domain.
pub fn valid_quota_time(unix_ms :: Int, monotonic_ns :: Int) -> Bool do
  monotonic_ns >= 0 && unix_ms >= 0 && unix_ms <= max_int() - millis_per_day()
end

pub fn max_value(a :: Int, b :: Int) -> Int do
  if a >= b do
    a
  else
    b
  end
end

pub fn round_up(value :: Int, unit :: Int) -> Int do
  if value <= 0 || unit <= 0 do
    0
  else
    1 + (value - 1) / unit
  end
end

# Common reservation primitive for daily bytes and scaled token credit.
# -1 means rejected. A nonnegative result is the new consumed budget,
# with 0 <= result <= limit. Check before addition so even an Int64-max
# request cannot wrap around into an admission.
pub fn reserve_budget(limit :: Int, used :: Int, bytes :: Int) -> Int do
  if limit < 0 || used < 0 || bytes < 0 || bytes > limit do
    -1
  else if used > limit - bytes do
    -1
  else
    used + bytes
  end
end

# Admission is the conjunction of all three successful reservations. Keep
# the individual results so the caller can distinguish rate and daily denial.
pub fn quota_admitted(fits_burst :: Bool, reserved_daily :: Int, reserved_tokens :: Int) -> Bool do
  fits_burst && reserved_daily >= 0 && reserved_tokens >= 0
end

# The balance is measured in byte-nanoseconds. Check the time to fill
# BEFORE multiplying so a long idle interval or high rate cannot overflow.
pub fn refill_credit(capacity :: Int, credit :: Int, elapsed :: Int, rate :: Int) -> Int do
  if capacity < 0 || credit < 0 || credit > capacity || elapsed < 0 || rate <= 0 do
    0
  else if elapsed >= round_up(capacity - credit, rate) do
    capacity
  else
    credit + elapsed * rate
  end
end

pub fn daily_usage(previous_day :: Int, observed_day :: Int, used :: Int) -> Int do
  if observed_day > previous_day do
    0
  else
    used
  end
end

# If credit is missing, no further refill is possible until the observed
# monotonic clock catches the retained watermark. Round the *combined*
# delay up, splitting whole seconds and remainders before adding: two
# representable nanosecond delays can have an unrepresentable Int sum.
pub fn rate_retry_seconds(lag_ns :: Int, refill_ns :: Int) -> Int do
  if lag_ns < 0 || refill_ns <= 0 do
    0
  else
    let unit = nanos_per_second()
    lag_ns / unit + refill_ns / unit + round_up(lag_ns % unit + refill_ns % unit, unit)
  end
end

# The actor's validated limits, retained state and sampled clocks define
# the total input domain of assess. A retained day can be later than the
# sampled day after a clock correction; startup usage can exceed the cap.
# The checked result-law premise selects this actual boundary predicate.
pub fn valid_assess_domain(limits :: ProjectLimits,
  state :: ProjectState,
  now :: QuotaTime,
  bytes :: Int) -> Bool do
  let valid_limits = limits.bytes_per_second > 0
    && limits.burst_bytes > 0
    && limits.burst_bytes <= 9223372036
    && limits.daily_bytes >= 0
  if valid_limits do
    state.credit >= 0
      && state.credit <= limits.burst_bytes * 1000000000
      && state.monotonic_ns >= 0
      && state.utc_day >= 0
      && state.utc_day <= 106751991166
      && state.used_bytes >= 0
      && now.unix_ms >= 0
      && now.unix_ms <= 9223372036768375807
      && now.monotonic_ns >= 0
      && bytes >= 0
  else
    false
  end
end

# Pure transition used by ProjectQuota and its executable law/regressions.
# Inputs are validated actor limits, clock and nonnegative byte count,
# with a reachable state (including possibly over-quota startup usage).
pub fn assess(limits :: ProjectLimits,
  state :: ProjectState,
  now :: QuotaTime,
  bytes :: Int) -> (ProjectState, QuotaDecision) do
  let capacity = limits.burst_bytes * nanos_per_second()
  let monotonic_ns = max_value(state.monotonic_ns, now.monotonic_ns)
  let elapsed = monotonic_ns - state.monotonic_ns
  let credit = refill_credit(capacity, state.credit, elapsed, limits.bytes_per_second)
  let day = max_value(state.utc_day, utc_day(now.unix_ms))
  let used = daily_usage(state.utc_day, day, state.used_bytes)
  let current = ProjectState {
    credit: credit,
    monotonic_ns: monotonic_ns,
    utc_day: day,
    used_bytes: used
  }
  # A request larger than the burst can only retry as a smaller batch.
  let fits_burst = reserve_budget(limits.burst_bytes, 0, bytes) >= 0
  let cost = if fits_burst do
    bytes * nanos_per_second()
  else
    capacity
  end
  let wait_ns = round_up(max_value(0, cost - credit), limits.bytes_per_second)
  let rate_wait_seconds = rate_retry_seconds(monotonic_ns - now.monotonic_ns, wait_ns)
  let reserved_daily = reserve_budget(limits.daily_bytes, used, bytes)
  let reserved_tokens = reserve_budget(capacity, capacity - credit, cost)
  if quota_admitted(fits_burst, reserved_daily, reserved_tokens) do
    return (ProjectState {
        credit: capacity - reserved_tokens,
        monotonic_ns: monotonic_ns,
        utc_day: day,
        used_bytes: reserved_daily
      },
      Admitted)
  else if reserved_daily < 0 do
    let until_midnight_ms = (day + 1) * millis_per_day() - now.unix_ms
    return (current,
      DailyQuotaExceeded(max_value(round_up(until_midnight_ms, 1_000), rate_wait_seconds)))
  else
    (current, RateLimited(max_value(1, rate_wait_seconds)))
  end
end
