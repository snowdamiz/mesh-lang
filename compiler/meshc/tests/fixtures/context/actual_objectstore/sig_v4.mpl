pub struct QueryParameter do
  name :: String
  value :: String
end

pub struct SigningScope do
  host :: String
  region :: String
  access_key :: String
end

pub struct SignedRequest do
  target :: String
  authorization :: String
  payload_hash :: String
  timestamp :: String
end

pub struct SigningHeader do
  name :: String
  value :: String
end

pub fn is_unreserved(byte :: Int) -> Bool do
  (byte >= 65 && byte <= 90)
    || (byte >= 97 && byte <= 122)
    || (byte >= 48 && byte <= 57)
    || byte == 45
    || byte == 46
    || byte == 95
    || byte == 126
end

fn encode_byte(byte :: Int, preserve_slash :: Bool) -> String do
  if is_unreserved(byte) || (preserve_slash && byte == 47) do
    let ascii = " !\"#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_`abcdefghijklmnopqrstuvwxyz{|}~"
    String.slice(ascii, byte - 32, byte - 31)
  else
    let hex = "0123456789ABCDEF"
    let high = byte / 16
    let low = byte % 16
    "%#{String.slice(hex, high, high + 1)}#{String.slice(hex, low, low + 1)}"
  end
end

pub fn uri_encode(text :: String, preserve_slash :: Bool) -> String do
  let bytes = Bytes.to_list(Bytes.from_utf8(text))
  let encoded = List.map(bytes, fn byte -> encode_byte(byte, preserve_slash) end)
  String.join(encoded, "")
end

fn compare_text(left :: String, right :: String) -> Int do
  if left == right do
    0
  else if left < right do
    -1
  else
    1
  end
end

fn compare_parameters(left :: QueryParameter, right :: QueryParameter) -> Int do
  if left.name == right.name do
    compare_text(left.value, right.value)
  else
    compare_text(left.name, right.name)
  end
end

pub fn canonical_query(parameters :: List<QueryParameter>) -> String do
  let encoded = List.map(parameters,
    fn parameter -> QueryParameter {
      name: uri_encode(parameter.name, false),
      value: uri_encode(parameter.value, false)
    } end)
  let sorted = List.sort(encoded, compare_parameters)
  String.join(List.map(sorted, fn parameter -> "#{parameter.name}=#{parameter.value}" end), "&")
end

fn derive_and_destroy(key :: SecretBytes, message :: String) -> Result<SecretBytes, CryptoError> do
  let next = Crypto.hmac_sha256(key, Bytes.from_utf8(message))
  Secret.destroy(key)
  next
end

pub fn signing_key(secret :: String) -> Result<SecretBytes, CryptoError> do
  Secret.from_bytes(Bytes.from_utf8("AWS4#{secret}"))
end

fn signature(key :: borrow SecretBytes,
  date :: String,
  region :: String,
  message :: String) -> Result<Bytes, CryptoError> do
  let date_key = Crypto.hmac_sha256(key, Bytes.from_utf8(date))?
  let region_key = derive_and_destroy(date_key, region)?
  let service_key = derive_and_destroy(region_key, "s3")?
  let request_key = derive_and_destroy(service_key, "aws4_request")?
  let tag = Crypto.hmac_sha256_tag(request_key, Bytes.from_utf8(message))
  Secret.destroy(request_key)
  tag
end

pub fn sign_request(scope :: SigningScope,
  key :: borrow SecretBytes,
  method :: String,
  path :: String,
  parameters :: List<QueryParameter>,
  payload :: Bytes,
  timestamp :: String) -> Result<SignedRequest, String> do
  sign_request_with_headers(scope, key, method, path, parameters, payload, timestamp, [])
end

# Extra headers must be unique, lowercase and already in canonical form.
pub fn sign_request_with_headers(scope :: SigningScope,
  key :: borrow SecretBytes,
  method :: String,
  path :: String,
  parameters :: List<QueryParameter>,
  payload :: Bytes,
  timestamp :: String,
  extra_headers :: List<SigningHeader>) -> Result<SignedRequest, String> do
  let date = String.slice(timestamp, 0, 8)
  let uri = uri_encode(path, true)
  let query = canonical_query(parameters)
  let payload_hash = Crypto.sha256_hex(payload)
  let headers = List.concat([
      SigningHeader { name: "host", value: scope.host },
      SigningHeader { name: "x-amz-content-sha256", value: payload_hash },
      SigningHeader { name: "x-amz-date", value: timestamp }
    ],
    extra_headers)
  let sorted = List.sort(headers, fn left, right -> compare_text(left.name, right.name) end)
  let signed_headers = String.join(List.map(sorted, fn header -> header.name end), ";")
  let headers = String.join(List.map(sorted, fn header -> "#{header.name}:#{header.value}\n" end),
    "")
  let canonical = "#{method}\n#{uri}\n#{query}\n#{headers}\n#{signed_headers}\n#{payload_hash}"
  let credential_scope = "#{date}/#{scope.region}/s3/aws4_request"
  let canonical_hash = Crypto.sha256_hex(Bytes.from_utf8(canonical))
  let string_to_sign = "AWS4-HMAC-SHA256\n#{timestamp}\n#{credential_scope}\n#{canonical_hash}"
  case signature(key, date, scope.region, string_to_sign) do
    Ok(tag) ->
      let target = if query == "" do
        uri
      else
        "#{uri}?#{query}"
      end
      let authorization = "AWS4-HMAC-SHA256 Credential=#{scope.access_key}/#{credential_scope}, SignedHeaders=#{signed_headers}, Signature=#{Bytes.to_hex(tag)}"
      Ok(SignedRequest {
        target: target,
        authorization: authorization,
        payload_hash: payload_hash,
        timestamp: timestamp
      })
    Err(_) -> Err("SigV4 signing failed")
  end
end
