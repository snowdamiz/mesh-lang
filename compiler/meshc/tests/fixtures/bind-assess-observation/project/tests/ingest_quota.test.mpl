from IngestQuota import (
  ActorIngestQuota,
  IngestQuota,
  ProjectLimits,
  ProjectState,
  QuotaConfig,
  QuotaDecision,
  QuotaError,
  QuotaTime,
  UsageSnapshot,
  assess,
  daily_usage,
  max_value,
  quota_admitted,
  rate_retry_seconds,
  refill_credit,
  reserve_budget,
  round_up,
  start_ingest_quota,
  start_ingest_quota_with_clock,
  utc_day,
  valid_assess_domain,
  valid_project_limits,
  valid_quota_time,
  valid_reply_timeout
)

service TestClock do
  fn init(now :: QuotaTime) -> QuotaTime do
    now
  end

  call Read() :: QuotaTime do |now|
    (now, now)
  end

  call Set(next :: QuotaTime) :: Unit do |_now|
    (next, ())
  end
end

fn limits(rate :: Int, burst :: Int, daily :: Int) -> ProjectLimits do
  ProjectLimits { bytes_per_second: rate, burst_bytes: burst, daily_bytes: daily }
end

fn config(a :: ProjectLimits, b :: ProjectLimits, timeout_ms :: Int) -> QuotaConfig do
  QuotaConfig { projects: %{1 => a, 2 => b}, reply_timeout_ms: timeout_ms }
end

fn time(unix_ms :: Int, monotonic_ns :: Int) -> QuotaTime do
  QuotaTime { unix_ms: unix_ms, monotonic_ns: monotonic_ns }
end

fn require<T>(result :: T!String) -> T do
  case result do
    Ok(value) -> value
    Err(message) ->
      panic(message)
      require(result)
  end
end

fn start(settings :: QuotaConfig,
  initial :: QuotaTime,
  usage :: Option<UsageSnapshot>) -> (ActorIngestQuota, Pid) do
  let clock = TestClock.start(initial)
  let quota = require(start_ingest_quota_with_clock(settings,
    usage,
    fn -> TestClock.read(clock) end))
  (quota, clock)
end

fn admit<Q>(quota :: Q,
  project :: Int,
  bytes :: Int) -> QuotaDecision!QuotaError where Q: IngestQuota do
  quota.admit(project, bytes)
end

test("project A spends its small synthetic bucket while B retains independent credit") do
  let (quota, clock) = start(config(limits(200, 400, 1_200), limits(200, 400, 1_200), 3_000),
    time(0, 0),
    None)
  assert_eq(admit(quota, 1, 400), Ok(Admitted))
  assert_eq(admit(quota, 1, 400), Ok(RateLimited(2)))
  assert_eq(admit(quota, 2, 200), Ok(Admitted))
  assert_eq(admit(quota, 1, 200), Ok(RateLimited(1)))
  assert_eq(admit(quota, 2, 200), Ok(Admitted))
  TestClock.set(clock, time(1_000, 1_000_000_000))
  assert_eq(admit(quota, 1, 200), Ok(Admitted))
  assert_eq(admit(quota, 2, 200), Ok(Admitted))
end

test("concurrent requests cannot overspend a project's daily bytes") do
  let (quota, _) = start(config(limits(200, 1_200, 400), limits(200, 1_200, 400), 3_000),
    time(0, 0),
    None)
  let calls = for _ in 0..3 do
    Job.async(fn -> admit(quota, 1, 200) end)
  end
  let replies = List.map(calls, fn(request) -> require(Job.await(request)) end)
  assert_eq(List.length(List.filter(replies, fn r -> r == Ok(Admitted) end)), 2)
  assert_eq(List.length(List.filter(replies, fn r -> r == Ok(DailyQuotaExceeded(86_400)) end)), 1)
  assert_eq(admit(quota, 2, 400), Ok(Admitted))
end

test("the compiled reservation primitive rejects invalid or excessive usage before adding") do
  let largest = 9_223_372_036_854_775_807
  assert_eq(reserve_budget(10, 4, 6), 10)
  assert_eq(reserve_budget(10, 4, 7), -1)
  assert_eq(reserve_budget(10, 10, 0), 10)
  assert_eq(reserve_budget(10, 11, 0), -1)
  assert_eq(reserve_budget(-1, 0, 0), -1)
  assert_eq(reserve_budget(10, -1, 0), -1)
  assert_eq(reserve_budget(10, 0, -1), -1)
  assert_eq(reserve_budget(largest, largest - 1, 1), largest)
  assert_eq(reserve_budget(largest, largest, 1), -1)
  assert_eq(reserve_budget(10, 0, largest), -1)
  # Fixed-point token consumption uses the same primitive.
  assert_eq(reserve_budget(8_000_000_000, 6_500_000_000, 1_000_000_000), 7_500_000_000)
  assert_eq(reserve_budget(8_000_000_000, 6_500_000_000, 2_000_000_000), -1)
  assert(quota_admitted(true, 10, 8_000_000_000))
  assert(!quota_admitted(false, 10, 8_000_000_000))
  assert(!quota_admitted(true, -1, 8_000_000_000))
  assert(!quota_admitted(true, 10, -1))
end

test("compiled rounding and refill preserve fractional credit and saturate without overflow") do
  let largest = 9_223_372_036_854_775_807
  assert_eq(round_up(0, 4), 0)
  assert_eq(round_up(5, 0), 0)
  assert_eq(round_up(-1, 4), 0)
  assert_eq(round_up(8, 4), 2)
  assert_eq(round_up(9, 4), 3)
  assert_eq(round_up(largest, 2), 4_611_686_018_427_387_904)
  assert_eq(refill_credit(8_000_000_000, 0, 249_999_999, 4), 999_999_996)
  assert_eq(refill_credit(8_000_000_000, 999_999_996, 1, 4), 1_000_000_000)
  assert_eq(refill_credit(10, 1, 2, 4), 9)
  assert_eq(refill_credit(10, 1, 3, 4), 10)
  assert_eq(refill_credit(largest, 0, largest, largest), largest)
  assert_eq(refill_credit(10, 11, 1, 1), 0)
  assert_eq(refill_credit(10, 0, 1, 0), 0)
end

test("compiled rate retry rounding combines clock lag and refill without overflow") do
  let largest = 9_223_372_036_854_775_807
  assert_eq(rate_retry_seconds(0, 1), 1)
  assert_eq(rate_retry_seconds(500_000_000, 500_000_000), 1)
  assert_eq(rate_retry_seconds(500_000_001, 500_000_000), 2)
  assert_eq(rate_retry_seconds(1_500_000_000, 1_500_000_000), 3)
  assert_eq(rate_retry_seconds(1, 1_000_000_000), 2)
  assert_eq(rate_retry_seconds(largest, largest), 18_446_744_074)
  # A regression alone is not a wait if existing credit suffices.
  assert_eq(rate_retry_seconds(largest, 0), 0)
  assert_eq(rate_retry_seconds(-1, 1), 0)
  assert_eq(rate_retry_seconds(0, -1), 0)
end

fn assert_state(state :: ProjectState, credit :: Int, stamp :: Int, day :: Int, used :: Int) do
  assert_eq(state.credit, credit)
  assert_eq(state.monotonic_ns, stamp)
  assert_eq(state.utc_day, day)
  assert_eq(state.used_bytes, used)
end

test("compiled assess observes both clocks but debits both budgets only on admission") do
  let policy = limits(2, 4, 5)
  let initial = ProjectState {
    credit: 1_000_000_000,
    monotonic_ns: 2_000_000_000,
    utc_day: 0,
    used_bytes: 4
  }
  let now = time(2_000, 2_500_000_000)
  # Daily rejection must not consume newly refilled tokens.
  let (denied_daily, daily_decision) = assess(policy, initial, now, 2)
  assert_eq(daily_decision, DailyQuotaExceeded(86_398))
  assert_state(denied_daily, 2_000_000_000, 2_500_000_000, 0, 4)
  let (admitted, admission) = assess(policy, denied_daily, now, 1)
  assert_eq(admission, Admitted)
  assert_state(admitted, 1_000_000_000, 2_500_000_000, 0, 5)
  # A later UTC day resets usage even on rate denial. A backwards
  # monotonic observation cannot refill; neither reservation is spent.
  let (rolled, rate_decision) = assess(policy, admitted, time(86_400_000, 2_000_000_000), 2)
  assert_eq(rate_decision, RateLimited(1))
  assert_state(rolled, 1_000_000_000, 2_500_000_000, 1, 0)
  # Both clocks regress, but sufficient retained credit is usable.
  let (retained, retained_decision) = assess(policy, rolled, time(86_399_999, 2_000_000_000), 1)
  assert_eq(retained_decision, Admitted)
  assert_state(retained, 0, 2_500_000_000, 1, 1)
  let (regressed, regressed_decision) = assess(policy, retained, time(0, 0), 1)
  assert_eq(regressed_decision, RateLimited(3))
  assert_state(regressed, 0, 2_500_000_000, 1, 1)
  let (partial, partial_decision) = assess(policy, regressed, time(86_400_000, 2_999_999_999), 1)
  assert_eq(partial_decision, RateLimited(1))
  assert_state(partial, 999_999_998, 2_999_999_999, 1, 1)
  let (exact, exact_decision) = assess(policy, partial, time(86_400_000, 3_000_000_000), 1)
  assert_eq(exact_decision, Admitted)
  assert_state(exact, 0, 3_000_000_000, 1, 2)
  let largest = 9_223_372_036_854_775_807
  let (full, full_decision) = assess(policy, exact, time(86_400_000, largest), 0)
  assert_eq(full_decision, Admitted)
  assert_state(full, 4_000_000_000, largest, 1, 2)
  # Even a full bucket cannot admit beyond burst. On the next day the
  # entire daily allowance fits, so this is solely a rate denial.
  let (oversized, oversized_decision) = assess(policy, full, time(172_800_000, largest), 5)
  assert_eq(oversized_decision, RateLimited(1))
  assert_state(oversized, 4_000_000_000, largest, 2, 0)
end

test("compiled assess keeps retry and reservation arithmetic safe at signed Int bounds") do
  let largest = 9_223_372_036_854_775_807
  let burst = 9_223_372_036
  let capacity = 9_223_372_036_000_000_000
  let policy = limits(1, burst, largest)
  let empty = ProjectState { credit: 0, monotonic_ns: largest, utc_day: 0, used_bytes: 1 }
  # Watermark catch-up plus refill exceeds Int in nanoseconds, but not
  # in ceiling seconds. Exercise both denial outcomes with that delay.
  let (rate_denied, rate_decision) = assess(policy, empty, time(0, 0), burst)
  assert_eq(rate_decision, RateLimited(18_446_744_073))
  assert_state(rate_denied, 0, largest, 0, 1)
  let (daily_denied, daily_decision) = assess(limits(1, burst, burst), empty, time(0, 0), burst)
  assert_eq(daily_decision, DailyQuotaExceeded(18_446_744_073))
  assert_state(daily_denied, 0, largest, 0, 1)
  let seeded = ProjectState {
    credit: capacity,
    monotonic_ns: largest,
    utc_day: 0,
    used_bytes: largest - 1
  }
  let now = time(86_399_999, 0)
  let (unchanged, overflow_decision) = assess(policy, seeded, now, 2)
  # Enough held tokens means a daily-only delay even with maximum lag.
  assert_eq(overflow_decision, DailyQuotaExceeded(1))
  assert_state(unchanged, capacity, largest, 0, largest - 1)
  let (at_limit, at_limit_decision) = assess(policy, unchanged, now, 1)
  assert_eq(at_limit_decision, Admitted)
  assert_state(at_limit, capacity - 1_000_000_000, largest, 0, largest)
end

test("compiled configuration and clock guards respect signed Int bounds and day rollover") do
  assert(valid_reply_timeout(1))
  assert(valid_reply_timeout(9_223_372_036_854))
  assert(!valid_reply_timeout(9_223_372_036_855))
  assert(!valid_reply_timeout(0))
  assert(valid_project_limits(1, 9_223_372_036, 0))
  assert(!valid_project_limits(1, 9_223_372_037, 0))
  assert(!valid_project_limits(1, 1, -1))
  assert(!valid_project_limits(0, 1, 1))
  assert(valid_quota_time(9_223_372_036_768_375_807, 0))
  assert(!valid_quota_time(9_223_372_036_768_375_808, 0))
  assert(!valid_quota_time(0, -1))
  assert(!valid_quota_time(-1, 0))
  assert_eq(utc_day(86_399_999), 0)
  assert_eq(utc_day(86_400_000), 1)
  assert_eq(max_value(2, 1), 2)
  assert_eq(max_value(1, 2), 2)
  assert_eq(daily_usage(2, 1, 7), 7)
  assert_eq(daily_usage(2, 2, 7), 7)
  assert_eq(daily_usage(2, 3, 7), 0)
end

test("token refill retains sub-byte credit and rounds Retry-After up") do
  let (quota, clock) = start(config(limits(4, 8, 13), limits(1, 1, 1), 3_000), time(0, 0), None)
  assert_eq(admit(quota, 1, 8), Ok(Admitted))
  assert_eq(admit(quota, 1, 5), Ok(RateLimited(2)))
  TestClock.set(clock, time(100, 100_000_000))
  assert_eq(admit(quota, 1, 1), Ok(RateLimited(1)))
  TestClock.set(clock, time(249, 249_999_999))
  assert_eq(admit(quota, 1, 1), Ok(RateLimited(1)))
  TestClock.set(clock, time(250, 250_000_000))
  assert_eq(admit(quota, 1, 1), Ok(Admitted))
  TestClock.set(clock, time(1_000, 1_000_000_000))
  assert_eq(admit(quota, 1, 3), Ok(Admitted))
  assert_eq(admit(quota, 1, 2), Ok(DailyQuotaExceeded(86_399)))
end

test("the startup snapshot seeds daily bytes for each project and midnight clears them") do
  let midnight = 2 * 86_400_000
  let usage = UsageSnapshot { utc_day: utc_day(midnight - 1), bytes_by_project: %{1 => 8, 2 => 1} }
  let (quota, clock) = start(config(limits(1, 10, 10), limits(1, 12, 12), 3_000),
    time(midnight - 1_001, 0),
    Some(usage))
  assert_eq(admit(quota, 1, 3), Ok(DailyQuotaExceeded(2)))
  assert_eq(admit(quota, 1, 2), Ok(Admitted))
  assert_eq(admit(quota, 2, 11), Ok(Admitted))
  TestClock.set(clock, time(midnight - 1, 0))
  assert_eq(admit(quota, 1, 1), Ok(DailyQuotaExceeded(1)))
  TestClock.set(clock, time(midnight, 0))
  assert_eq(admit(quota, 1, 8), Ok(Admitted))
  assert_eq(admit(quota, 1, 1), Ok(RateLimited(1)))
  TestClock.set(clock, time(midnight - 1, 2_000_000_000))
  assert_eq(admit(quota, 1, 2), Ok(Admitted))
  assert_eq(admit(quota, 1, 1), Ok(DailyQuotaExceeded(86_401)))
end

test("when both limits block a request Retry-After covers both") do
  let midnight = 86_400_000
  let (quota, clock) = start(config(limits(1, 10, 10), limits(1, 1, 1), 3_000),
    time(midnight - 1, 0),
    None)
  assert_eq(admit(quota, 1, 10), Ok(Admitted))
  assert_eq(admit(quota, 1, 8), Ok(DailyQuotaExceeded(8)))
  TestClock.set(clock, time(midnight + 7_999, 8_000_000_000))
  assert_eq(admit(quota, 1, 8), Ok(Admitted))
end

test("a same-day seed already above quota denies even an empty reservation until the next day") do
  let usage = UsageSnapshot { utc_day: 0, bytes_by_project: %{1 => 11} }
  let (quota, clock) = start(config(limits(1, 10, 10), limits(1, 10, 10), 3_000),
    time(86_399_999, 0),
    Some(usage))
  assert_eq(admit(quota, 1, 0), Ok(DailyQuotaExceeded(1)))
  assert_eq(admit(quota, 1, 1), Ok(DailyQuotaExceeded(1)))
  assert_eq(admit(quota, 2, 10), Ok(Admitted))
  TestClock.set(clock, time(86_400_000, 0))
  assert_eq(admit(quota, 1, 10), Ok(Admitted))
end

test("a regressing monotonic clock does not refill twice and an invalid clock does not reserve") do
  let (quota, clock) = start(config(limits(2, 4, 10), limits(1, 1, 1), 3_000), time(0, 0), None)
  assert_eq(admit(quota, 1, 4), Ok(Admitted))
  TestClock.set(clock, time(1_000, 1_000_000_000))
  assert_eq(admit(quota, 1, 2), Ok(Admitted))
  TestClock.set(clock, time(500, 500_000_000))
  assert_eq(admit(quota, 1, 1), Ok(RateLimited(1)))
  TestClock.set(clock, time(1_000, 1_000_000_000))
  assert_eq(admit(quota, 1, 1), Ok(RateLimited(1)))
  TestClock.set(clock, time(1_500, -1))
  assert_eq(admit(quota, 1, 1), Err(QuotaUnavailable))
  TestClock.set(clock, time(1_500, 1_500_000_000))
  assert_eq(admit(quota, 1, 1), Ok(Admitted))
end

test("a regressing injected clock adds watermark catch-up to both denial delays") do
  let (quota, clock) = start(config(limits(2, 4, 10), limits(2, 4, 4), 3_000),
    time(86_399_999, 5_000_000_000),
    None)
  assert_eq(admit(quota, 1, 4), Ok(Admitted))
  assert_eq(admit(quota, 2, 4), Ok(Admitted))
  TestClock.set(clock, time(86_399_999, 1_500_000_000))
  # 3.5 seconds to the retained watermark, then 0.5 to refill.
  # Project 2's UTC midnight is only 1 ms away.
  assert_eq(admit(quota, 1, 1), Ok(RateLimited(4)))
  assert_eq(admit(quota, 2, 1), Ok(DailyQuotaExceeded(4)))
  TestClock.set(clock, time(86_402_999, 4_500_000_000))
  assert_eq(admit(quota, 1, 1), Ok(RateLimited(1)))
  assert_eq(admit(quota, 2, 1), Ok(RateLimited(1)))
  TestClock.set(clock, time(86_403_999, 5_500_000_000))
  assert_eq(admit(quota, 1, 1), Ok(Admitted))
  assert_eq(admit(quota, 2, 1), Ok(Admitted))
end

test("older snapshots are ignored and a non-admissible byte count cannot corrupt either limit") do
  let usage = UsageSnapshot { utc_day: 1, bytes_by_project: %{1 => 100} }
  let (quota, _) = start(config(limits(1, 10, 10), limits(1, 1, 1), 3_000),
    time(2 * 86_400_000, 0),
    Some(usage))
  assert_eq(admit(quota, 3, 1), Err(UnknownProject))
  assert_eq(admit(quota, 1, -1), Err(InvalidByteCount))
  assert_eq(admit(quota, 1, 9_223_372_036_854_775_807), Ok(DailyQuotaExceeded(86_400)))
  assert_eq(admit(quota, 1, 10), Ok(Admitted))
end

test("a batch over the burst ceiling is rejected even from a full bucket") do
  let (quota, _) = start(config(limits(3, 10, 100), limits(1, 1, 1), 3_000), time(0, 0), None)
  assert_eq(admit(quota, 1, 11), Ok(RateLimited(1)))
  assert_eq(admit(quota, 1, 10), Ok(Admitted))
end

test("an expired admission returns unavailable and leaves quota for the next request") do
  let valid = limits(1, 10, 10)
  let clock = TestClock.start(time(0, 0))
  let quota = require(start_ingest_quota_with_clock(config(valid, valid, 100),
    None,
    fn do
      let now = TestClock.read(clock)
      if now.unix_ms == 1 do
        Timer.sleep(300)
      end
      now
    end))
  TestClock.set(clock, time(1, 0))
  assert_eq(admit(quota, 1, 10), Err(QuotaUnavailable))
  TestClock.set(clock, time(2, 0))
  Timer.sleep(350)
  assert_eq(admit(quota, 1, 10), Ok(Admitted))
end

test("invalid startup inputs fail and a production-clock actor admits valid bytes") do
  let valid = limits(1, 1, 1)
  let clock = fn -> time(0, 0) end
  case start_ingest_quota_with_clock(config(limits(0, 1, 1), valid, 3_000), None, clock) do
    Err(message) -> assert_eq(message, "invalid quota limits for project 1")
    Ok(_) -> assert(false)
  end
  case start_ingest_quota_with_clock(config(valid, valid, 0), None, clock) do
    Err(message) -> assert_eq(message, "invalid quota reply timeout")
    Ok(_) -> assert(false)
  end
  let future = UsageSnapshot { utc_day: 1, bytes_by_project: %{} }
  case start_ingest_quota_with_clock(config(valid, valid, 3_000), Some(future), clock) do
    Err(message) -> assert_eq(message, "invalid usage snapshot day")
    Ok(_) -> assert(false)
  end
  let negative = UsageSnapshot { utc_day: 0, bytes_by_project: %{1 => -1} }
  case start_ingest_quota_with_clock(config(valid, valid, 3_000), Some(negative), clock) do
    Err(message) -> assert_eq(message, "negative usage for project 1")
    Ok(_) -> assert(false)
  end
  let quota = require(start_ingest_quota(config(valid, valid, 3_000), None))
  assert_eq(admit(quota, 1, 1), Ok(Admitted))
end

test("assessment domain admits bounded reachable states including backward clocks and over-cap usage") do
  let settings = limits(1, 9223372036, 0)
  let state = ProjectState {
    credit: 9223372036000000000,
    monotonic_ns: 9223372036854775807,
    utc_day: 106751991166,
    used_bytes: 9223372036854775807
  }
  assert_eq(valid_assess_domain(settings, state, time(0, 0), 9223372036854775807), true)
  assert_eq(valid_assess_domain(settings, state, time(9223372036768375807, 0), 0), true)
  assert_eq(valid_assess_domain(settings, state, time(9223372036768375808, 0), 0), false)
  assert_eq(valid_assess_domain(settings, state, time(0, -1), 0), false)
  assert_eq(valid_assess_domain(settings, state, time(0, 0), -1), false)
  assert_eq(valid_assess_domain(limits(1, 9223372037, 0), state, time(0, 0), 0), false)
  assert_eq(valid_assess_domain(limits(0, 9223372036, 0), state, time(0, 0), 0), false)
  assert_eq(valid_assess_domain(limits(1, 9223372036, -1), state, time(0, 0), 0), false)
end

test("assessment domain rejects inconsistent retained credit, usage and day") do
  let settings = limits(1, 1, 0)
  let now = time(0, 0)
  assert_eq(valid_assess_domain(settings,
      ProjectState { credit: 1000000000, monotonic_ns: 0, utc_day: 0, used_bytes: 1 },
      now,
      0),
    true)
  assert_eq(valid_assess_domain(settings,
      ProjectState { credit: 1000000001, monotonic_ns: 0, utc_day: 0, used_bytes: 0 },
      now,
      0),
    false)
  assert_eq(valid_assess_domain(settings,
      ProjectState { credit: -1, monotonic_ns: 0, utc_day: 0, used_bytes: 0 },
      now,
      0),
    false)
  assert_eq(valid_assess_domain(settings,
      ProjectState { credit: 0, monotonic_ns: -1, utc_day: 0, used_bytes: 0 },
      now,
      0),
    false)
  assert_eq(valid_assess_domain(settings,
      ProjectState { credit: 0, monotonic_ns: 0, utc_day: -1, used_bytes: 0 },
      now,
      0),
    false)
  assert_eq(valid_assess_domain(settings,
      ProjectState { credit: 0, monotonic_ns: 0, utc_day: 106751991167, used_bytes: 0 },
      now,
      0),
    false)
  assert_eq(valid_assess_domain(settings,
      ProjectState { credit: 0, monotonic_ns: 0, utc_day: 0, used_bytes: -1 },
      now,
      0),
    false)
end
