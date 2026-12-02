pub struct Confirmation do
  key :: String
  confirmed_at :: Int
end

pub struct SdkRetryCache do
  entries :: Map<String, Int>
  order :: Queue<Confirmation>
  limit :: Int
end

# Ten minutes at 2,000 confirmations per second, with room for bursts.
fn capacity() -> Int = 1_250_000

fn lifetime_ns() -> Int = 600_000_000_000

fn bounded_capacity(requested :: Int) -> Int do
  if requested < 1 do
    1
  else if requested > capacity() do
    capacity()
  else
    requested
  end
end

fn valid_project_id(project_id :: Int) -> Bool do
  project_id >= 1 && project_id <= 4_294_967_295
end

# Only canonical authenticated-project/SDK-UUID keys may occupy the cache.
fn valid_retry_key(key :: String) -> Bool do
  if String.length(key) < 38 || String.length(key) > 47 do
    return false
  end
  case String.split(key, "/") do
    [project, batch] ->
      case String.to_int(project) do
        Some(project_id) ->
          valid_project_id(project_id) && project == "#{project_id}"
            && Regex.is_match(~r/\A[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\z/, batch)
        None -> false
      end
    _ -> false
  end
end

## Use the project from the authenticated ingest grant, never the body.
## Normalize the UUID exactly as the SDK decoder and segment writer do.
pub fn retry_key(project_id :: Int, batch_id :: String) -> Option<String> do
  let key = "#{project_id}/#{String.to_lower(batch_id)}"
  if valid_retry_key(key) do
    Some(key)
  else
    None
  end
end

fn fresh_confirmation(confirmed_at :: Int, now :: Int) -> Bool do
  # A backwards/invalid clock must not yield a hit. Subtraction below
  # cannot overflow for ordered, nonnegative monotonic timestamps.
  confirmed_at >= 0 && now >= confirmed_at && now - confirmed_at < lifetime_ns()
end

fn should_record_confirmation(stored :: Bool, now :: Int, known :: Bool, previous :: Int) -> Bool do
  stored && now >= 0 && (!known || now > previous)
end

fn evicts_current(known :: Bool, current :: Int, oldest :: Int) -> Bool do
  known && current == oldest
end

fn full(count :: Int, limit :: Int) -> Bool do
  count >= limit
end

pub fn empty_retry_cache() -> SdkRetryCache do
  empty_retry_cache_with_capacity(capacity())
end

## Smaller caches use the same transition and eviction path as production.
pub fn empty_retry_cache_with_capacity(requested :: Int) -> SdkRetryCache do
  SdkRetryCache { entries: Map.new(), order: Queue.new(), limit: bounded_capacity(requested) }
end

pub fn recently_confirmed(cache :: SdkRetryCache, key :: String, now :: Int) -> Bool do
  if Map.has_key(cache.entries, key) do
    fresh_confirmation(Map.get(cache.entries, key), now)
  else
    false
  end
end

## Settle a write, not a request admission or an HTTP reply. The caller
## supplies true only after the exact immutable append has been confirmed
## (including a verified reconciliation). Failed/uncertain writes cannot
## create or refresh an entry. The loader owns durable batch selection.
pub fn record_write_result(cache :: SdkRetryCache, key :: String, stored :: Bool, now :: Int) -> SdkRetryCache do
  let known = Map.has_key(cache.entries, key)
  let previous = if known do
    Map.get(cache.entries, key)
  else
    0
  end
  if !should_record_confirmation(stored, now, known, previous) || !valid_retry_key(key) do
    return cache
  end
  let cache = if full(Queue.size(cache.order), cache.limit) do
    let (oldest, rest) = Queue.pop(cache.order)
    # The same batch can have a newer confirmation after its original entry expired.
    let entries = if Map.has_key(cache.entries, oldest.key)
      && evicts_current(true, Map.get(cache.entries, oldest.key), oldest.confirmed_at) do
      Map.delete(cache.entries, oldest.key)
    else
      cache.entries
    end
    SdkRetryCache { entries: entries, order: rest, limit: cache.limit }
  else
    cache
  end
  SdkRetryCache {
    entries: Map.put(cache.entries, key, now),
    order: Queue.push(cache.order, Confirmation { key: key, confirmed_at: now }),
    limit: cache.limit
  }
end

## Historical grouped-writer API: this is the *confirmed-append-only*
## shorthand. Never call on enqueue, timeout, refusal, or a cached reply.
pub fn remember_confirmation(cache :: SdkRetryCache, key :: String, now :: Int) -> SdkRetryCache do
  record_write_result(cache, key, true, now)
end
