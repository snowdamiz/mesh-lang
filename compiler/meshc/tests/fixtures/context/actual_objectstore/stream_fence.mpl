from Listing import ListPage, terminal_page
from ObjectStore import (
  ConditionalPut,
  ObjectStore,
  WriteCondition,
  get_object_if_present,
  head_object_if_present,
  list_objects,
  put_object_conditionally
)
from SigV4 import SigningHeader, uri_encode

pub type AppendOutcome do
  Appended(Int)
  Reconciled(Int)
  SlotOccupied
end

pub type CloseOutcome do
  DataBeforeClose(String)
  StreamClosed(String)
end

pub type Retirement do
  PayloadRetired
  MarkerRetained
end

pub struct SlotMetadata do
  kind :: String
  write_id :: String
  digest :: String
end

pub fn slot_key(prefix :: String, index :: Int) -> Result<String, String> do
  if !valid_slot_index(index) || !String.ends_with(prefix, "/") || prefix == "/" do
    return Err("invalid stream slot")
  end
  let parts = String.split(prefix, "/")
  if List.contains(parts, ".") || List.contains(parts, "..") do
    return Err("invalid stream prefix")
  end
  let padded = "0000000000000000000#{index}"
  let length = String.length(padded)
  Ok("#{prefix}#{String.slice(padded, length - 19, length)}.slot")
end

pub fn valid_slot_index(index :: Int) -> Bool do
  index >= 0
end

pub fn valid_stream_cursor(previous :: Int) -> Bool do
  previous >= 0 && previous < 9223372036854775807
end

pub fn valid_retirement_index(index :: Int) -> Bool do
  index >= 1
end

pub fn next_index(previous :: Int) -> Result<Int, String> do
  if !valid_stream_cursor(previous) do
    return Err("invalid stream cursor")
  end
  Ok(previous + 1)
end

pub fn valid_write_id(write_id :: String) -> Bool do
  write_id != "" && String.length(write_id) <= 128 && uri_encode(write_id, false) == write_id
end

pub fn signed_metadata(kind :: String, write_id :: String, digest :: String) -> List<SigningHeader> do
  [
    SigningHeader { name: "x-amz-meta-bind-slot", value: kind },
    SigningHeader { name: "x-amz-meta-write-id", value: write_id },
    SigningHeader { name: "x-amz-meta-bind-sha256", value: digest }
  ]
end

fn required_header(headers :: Map<String, String>, name :: String) -> Result<String, String> do
  if !Map.has_key(headers, name) do
    return Err("missing slot header #{name}")
  end
  Ok(Map.get(headers, name))
end

# Decode the slot identity from an already obtained response; no I/O here.
pub fn slot_metadata(headers :: Map<String, String>) -> Result<SlotMetadata, String> do
  let kind = required_header(headers, "x-amz-meta-bind-slot")?
  let write_id = required_header(headers, "x-amz-meta-write-id")?
  let digest = required_header(headers, "x-amz-meta-bind-sha256")?
  if !valid_write_id(write_id) || String.length(digest) != 64 do
    return Err("invalid slot identity")
  end
  case Bytes.from_hex(digest) do
    Ok(_) -> ()
    Err(_) -> return Err("invalid slot digest")
  end
  case kind do
    "data" -> ()
    "closed" | "retired" ->
      if digest != Crypto.sha256_hex(Bytes.empty())
        || required_header(headers, "content-length")? != "0" do
        return Err("invalid stream marker")
      end
    _ -> return Err("invalid slot kind")
  end
  Ok(SlotMetadata { kind: kind, write_id: write_id, digest: digest })
end

## The gateway serializes logical writes per stream. Retries reuse the bytes and
## unique write ID of the attempt at last_confirmed + 1.
pub fn append_next(store :: ObjectStore,
  signing_key :: borrow SecretBytes,
  prefix :: String,
  last_confirmed :: Int,
  write_id :: String,
  body :: Bytes) -> Result<AppendOutcome, String> do
  if !valid_write_id(write_id) do
    return Err("invalid stream write ID")
  end
  if Bytes.length(body) == 0 do
    return Err("a stream segment must include its trailer")
  end
  let index = next_index(last_confirmed)?
  let key = slot_key(prefix, index)?
  let digest = Crypto.sha256_hex(body)
  let metadata = signed_metadata("data", write_id, digest)
  case put_object_conditionally(store,
    signing_key,
    key,
    body,
    WriteCondition.CreateOnly,
    metadata)? do
    ConditionalPut.Stored -> Ok(AppendOutcome.Appended(index))
    ConditionalPut.PreconditionFailed ->
      case get_object_if_present(store, signing_key, key, Bytes.length(body) + 65536)? do
        None -> Err("slot disappeared after conditional PUT conflict")
        Some(response) ->
          let actual = slot_metadata(response.headers)?
          if actual.kind != "data" || actual.write_id != write_id || actual.digest != digest do
            return Ok(AppendOutcome.SlotOccupied)
          end
          if Crypto.sha256_hex(response.body_bytes) != digest do
            return Err("stream retry payload digest mismatch")
          end
          Ok(AppendOutcome.Reconciled(index))
      end
  end
end

## The loader supplies its durable settled cursor. Data at the next slot must
## be loaded and settled before another close step may target the following key.
pub fn close_next(store :: ObjectStore,
  signing_key :: borrow SecretBytes,
  prefix :: String,
  last_settled :: Int,
  write_id :: String) -> Result<CloseOutcome, String> do
  if !valid_write_id(write_id) do
    return Err("invalid stream write ID")
  end
  let key = slot_key(prefix, next_index(last_settled)?)?
  let body = Bytes.empty()
  let metadata = signed_metadata("closed", write_id, Crypto.sha256_hex(body))
  let outcome = put_object_conditionally(store,
    signing_key,
    key,
    body,
    WriteCondition.CreateOnly,
    metadata)?
  case outcome do
    ConditionalPut.Stored -> ()
    ConditionalPut.PreconditionFailed ->
      case head_object_if_present(store, signing_key, key)? do
        None -> return Err("slot disappeared after close conflict")
        Some(response) ->
          case slot_metadata(response.headers)?.kind do
            "data" -> return Ok(CloseOutcome.DataBeforeClose(key))
            "closed" -> ()
            _ -> return Err("retired slot ahead of durable loader cursor")
          end
      end
  end
  let previous = slot_key(prefix, last_settled)?
  let page :: ListPage = list_objects(store, signing_key, prefix, Some(previous), 1)?
  if !terminal_page(page, key) do
    return Err("terminal LIST did not return exactly the close slot")
  end
  Ok(CloseOutcome.StreamClosed(key))
end

## Run after durable settlement and the replay retention period. Replacing the
## data with a marker keeps the key occupied even for very late create attempts.
pub fn retire_settled_slot(store :: ObjectStore,
  signing_key :: borrow SecretBytes,
  prefix :: String,
  index :: Int) -> Result<Retirement, String> do
  if !valid_retirement_index(index) do
    return Err("invalid retirement slot")
  end
  let key = slot_key(prefix, index)?
  case head_object_if_present(store, signing_key, key)? do
    None -> Err("settled slot missing during retirement")
    Some(response) ->
      let actual = slot_metadata(response.headers)?
      if actual.kind != "data" do
        return Ok(Retirement.MarkerRetained)
      end
      replace_payload(store, signing_key, key, actual, required_header(response.headers, "etag")?)
  end
end

fn replace_payload(store :: ObjectStore,
  signing_key :: borrow SecretBytes,
  key :: String,
  actual :: SlotMetadata,
  etag :: String) -> Result<Retirement, String> do
  let body = Bytes.empty()
  let metadata = signed_metadata("retired", actual.write_id, Crypto.sha256_hex(body))
  case put_object_conditionally(store,
    signing_key,
    key,
    body,
    WriteCondition.MatchETag(etag),
    metadata)? do
    ConditionalPut.Stored -> Ok(Retirement.PayloadRetired)
    ConditionalPut.PreconditionFailed -> Err("settled slot changed during retirement")
  end
end

## The caller verified this GET against the pinned digest before admission.
## Only its ETag can authorize the replacement.
pub fn retire_verified_settled_slot(store :: ObjectStore,
  signing_key :: borrow SecretBytes,
  prefix :: String,
  index :: Int,
  expected_response :: HttpResponse) -> Result<Retirement, String> do
  if !valid_retirement_index(index)
    || expected_response.status != 200
    || Bytes.length(expected_response.body_bytes) == 0 do
    return Err("retirement requires a successful data GET")
  end
  let actual = slot_metadata(expected_response.headers)?
  if actual.kind != "data" || actual.digest != Crypto.sha256_hex(expected_response.body_bytes) do
    return Err("retirement GET does not match its data identity")
  end
  replace_payload(store,
    signing_key,
    slot_key(prefix, index)?,
    actual,
    required_header(expected_response.headers, "etag")?)
end
