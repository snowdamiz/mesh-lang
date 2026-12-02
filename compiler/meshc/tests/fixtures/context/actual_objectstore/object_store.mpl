from SigV4 import (
  QueryParameter,
  SignedRequest,
  SigningHeader,
  SigningScope,
  sign_request,
  sign_request_with_headers,
  uri_encode
)
from Listing import ListPage, parse_list_page

pub struct ObjectStore do
  origin :: String
  scope :: SigningScope
  bucket_path :: String
  client :: Int
end

pub type WriteCondition do
  CreateOnly
  MatchETag(String)
end

pub type ConditionalPut do
  Stored
  PreconditionFailed
end

# Validate the request configuration before allocating an HTTP client.
# This is the existing signing alphabet/transport contract, not DNS validation.
pub fn validate_store_configuration(host :: String,
  bucket :: String,
  region :: String,
  access_key :: String,
  use_tls :: Bool) -> Result<(), String> do
  let host_characters = String.replace(host, ":", "")
  if host_characters == ""
    || String.to_lower(host) != host
    || uri_encode(host_characters, false) != host_characters do
    return Err("invalid object store host")
  end
  if !use_tls && !String.starts_with(host, "127.0.0.1:") do
    return Err("plaintext object store requires a loopback endpoint")
  end
  if bucket == "" || bucket == "." || bucket == ".." || uri_encode(bucket, false) != bucket do
    return Err("invalid object store bucket")
  end
  if region == ""
    || access_key == ""
    || uri_encode(region, false) != region
    || uri_encode(access_key, false) != access_key do
    return Err("invalid object store signing configuration")
  end
  Ok(())
end

pub fn open_store(host :: String,
  bucket :: String,
  region :: String,
  access_key :: String,
  use_tls :: Bool) -> Result<ObjectStore, String> do
  let _ = validate_store_configuration(host, bucket, region, access_key, use_tls)?
  let scheme = if use_tls do
    "https"
  else
    "http"
  end
  let scope = SigningScope { host: host, region: region, access_key: access_key }
  Ok(ObjectStore {
    origin: "#{scheme}://#{host}",
    scope: scope,
    bucket_path: "/#{bucket}",
    client: Http.client()
  })
end

pub fn close_store(store :: ObjectStore) do
  Http.client_close(store.client)
end

pub fn valid_key_length(byte_count :: Int) -> Bool do
  byte_count >= 1 && byte_count <= 1024
end

pub fn valid_list_limit(max_keys :: Int) -> Bool do
  max_keys >= 1 && max_keys <= 1000
end

pub fn object_path(store :: ObjectStore, key :: String) -> Result<String, String> do
  if !valid_key_length(Bytes.length(Bytes.from_utf8(key))) do
    return Err("invalid object key length")
  end
  let parts = String.split(key, "/")
  # Mesh Http parses the URL and normalizes dot segments before sending.
  if List.contains(parts, ".") || List.contains(parts, "..") do
    return Err("object key contains a dot segment")
  end
  Ok("#{store.bucket_path}/#{key}")
end

fn amz_timestamp() -> String do
  let iso = DateTime.to_iso8601(DateTime.utc_now())
  let seconds = String.slice(iso, 0, 19)
  "#{String.replace(String.replace(seconds, "-", ""), ":", "")}Z"
end

fn request_headers(request :: Int,
  host :: String,
  signed :: SignedRequest,
  response_limit :: Int) -> Int do
  request
    |> Http.header("host", host)
    |> Http.header("x-amz-date", signed.timestamp)
    |> Http.header("x-amz-content-sha256", signed.payload_hash)
    |> Http.header("authorization", signed.authorization)
    |> Http.max_redirects(0)
    |> Http.timeout(30000)
    |> Http.max_response_bytes(response_limit)
end

fn send_request(store :: ObjectStore,
  request :: Int,
  operation :: String) -> Result<HttpResponse, String> do
  case Http.send_with(store.client, request) do
    Ok(response) ->
      if response.status == 200 do
        Ok(response)
      else
        Err("#{operation}: HTTP #{response.status}")
      end
    Err(_) -> Err("#{operation}: HTTP transport failed")
  end
end

pub fn put_object(store :: ObjectStore,
  signing_key :: borrow SecretBytes,
  key :: String,
  body :: Bytes) -> Result<(), String> do
  let path = object_path(store, key)?
  let signed = sign_request(store.scope, signing_key, "PUT", path, [], body, amz_timestamp())?
  let request = Http.build(:put, "#{store.origin}#{signed.target}")
    |> request_headers(store.scope.host, signed, 65536)
    |> Http.body_bytes(body)
  let _ = send_request(store, request, "PUT")?
  Ok(())
end

# A name already present in the carried set cannot be signed a second time.
pub fn valid_metadata(headers :: List<SigningHeader>, names :: List<String>) -> Bool do
  case headers do
    [] -> true
    header :: rest ->
      String.starts_with(header.name, "x-amz-meta-")
        && header.name != "x-amz-meta-"
        && header.name == String.to_lower(header.name)
        && uri_encode(header.name, false) == header.name
        && header.value != ""
        && uri_encode(header.value, false) == header.value
        && !List.contains(names, header.name)
        && valid_metadata(rest, List.append(names, header.name))
  end
end

pub fn conditional_header(condition :: WriteCondition) -> Result<SigningHeader, String> do
  case condition do
    WriteCondition.CreateOnly -> Ok(SigningHeader { name: "if-none-match", value: "*" })
    WriteCondition.MatchETag(tag) ->
      let length = String.length(tag)
      if length < 3 || !String.starts_with(tag, "\"") || !String.ends_with(tag, "\"") do
        return Err("invalid object ETag")
      end
      let value = String.slice(tag, 1, length - 1)
      if uri_encode(value, false) != value do
        return Err("invalid object ETag")
      end
      Ok(SigningHeader { name: "if-match", value: tag })
  end
end

pub fn put_object_conditionally(store :: ObjectStore,
  signing_key :: borrow SecretBytes,
  key :: String,
  body :: Bytes,
  condition :: WriteCondition,
  metadata :: List<SigningHeader>) -> Result<ConditionalPut, String> do
  let conditional = conditional_header(condition)?
  if !valid_metadata(metadata, []) do
    return Err("invalid object write metadata")
  end
  let headers = [conditional] ++ metadata
  let path = object_path(store, key)?
  let signed = sign_request_with_headers(store.scope,
    signing_key,
    "PUT",
    path,
    [],
    body,
    amz_timestamp(),
    headers)?
  let request = Http.build(:put, "#{store.origin}#{signed.target}")
    |> request_headers(store.scope.host, signed, 65536)
    |> Http.body_bytes(body)
  let request = List.reduce(headers,
    request,
    fn handle, header -> Http.header(handle, header.name, header.value) end)
  case Http.send_with(store.client, request) do
    Ok(response) ->
      case response.status do
        200 -> Ok(ConditionalPut.Stored)
        412 -> Ok(ConditionalPut.PreconditionFailed)
        _ -> Err("conditional PUT: HTTP #{response.status}")
      end
    Err(_) -> Err("conditional PUT: outcome unknown (HTTP transport failed)")
  end
end

fn read_if_present(store :: ObjectStore,
  signing_key :: borrow SecretBytes,
  key :: String,
  method :: String,
  response_limit :: Int) -> Result<Option<HttpResponse>, String> do
  let path = object_path(store, key)?
  let signed = sign_request(store.scope,
    signing_key,
    method,
    path,
    [],
    Bytes.empty(),
    amz_timestamp())?
  let request = if method == "HEAD" do
    Http.build(:head, "#{store.origin}#{signed.target}")
  else
    Http.build(:get, "#{store.origin}#{signed.target}")
  end
  let request = request_headers(request, store.scope.host, signed, response_limit)
  case Http.send_with(store.client, request) do
    Ok(response) ->
      case response.status do
        200 -> Ok(Some(response))
        404 -> Ok(None)
        _ -> Err("#{method}: HTTP #{response.status}")
      end
    Err(_) -> Err("#{method}: HTTP transport failed")
  end
end

pub fn head_object_if_present(store :: ObjectStore,
  signing_key :: borrow SecretBytes,
  key :: String) -> Result<Option<HttpResponse>, String> do
  read_if_present(store, signing_key, key, "HEAD", 65536)
end

pub fn get_object_if_present(store :: ObjectStore,
  signing_key :: borrow SecretBytes,
  key :: String,
  response_limit :: Int) -> Result<Option<HttpResponse>, String> do
  read_if_present(store, signing_key, key, "GET", response_limit)
end

pub fn get_object(store :: ObjectStore,
  signing_key :: borrow SecretBytes,
  key :: String,
  response_limit :: Int) -> Result<Bytes, String> do
  let path = object_path(store, key)?
  let signed = sign_request(store.scope,
    signing_key,
    "GET",
    path,
    [],
    Bytes.empty(),
    amz_timestamp())?
  let request = Http.build(:get, "#{store.origin}#{signed.target}")
    |> request_headers(store.scope.host, signed, response_limit)
  let response = send_request(store, request, "GET")?
  Ok(response.body_bytes)
end

pub fn list_objects(store :: ObjectStore,
  signing_key :: borrow SecretBytes,
  prefix :: String,
  start_after :: Option<String>,
  max_keys :: Int) -> Result<ListPage, String> do
  if !valid_list_limit(max_keys) do
    return Err("ListObjectsV2 max_keys must be between 1 and 1000")
  end
  let parameters = [
    QueryParameter { name: "prefix", value: prefix },
    QueryParameter { name: "max-keys", value: "#{max_keys}" },
    QueryParameter { name: "list-type", value: "2" },
    QueryParameter { name: "encoding-type", value: "url" }
  ]
  let parameters = case start_after do
    Some(key) -> List.append(parameters, QueryParameter { name: "start-after", value: key })
    None -> parameters
  end
  let signed = sign_request(store.scope,
    signing_key,
    "GET",
    store.bucket_path,
    parameters,
    Bytes.empty(),
    amz_timestamp())?
  let request = Http.build(:get, "#{store.origin}#{signed.target}")
    |> request_headers(store.scope.host, signed, 8388608)
  let response = send_request(store, request, "LIST")?
  parse_list_page(response.body)
end
