pub struct ListPage do
  keys :: List<String>
  truncated :: Bool
end

# A max-keys=1 page must contain exactly the acknowledged key. A further
# page may already exist because the writer can proceed concurrently.
pub fn acknowledged_key_visible(page :: ListPage, expected :: String) -> Bool do
  page.keys == [expected]
end

# Unlike an ordinary visibility check, closure also requires no later key.
pub fn terminal_page(page :: ListPage, expected :: String) -> Bool do
  acknowledged_key_visible(page, expected) && !page.truncated
end

fn tag_value(xml :: String, name :: String) -> Result<String, String> do
  case String.split(xml, "<#{name}>") do
    [_, body] ->
      case String.split(body, "</#{name}>") do
        [value, _] -> Ok(value)
        _ -> Err("invalid ListObjectsV2 response")
      end
    _ -> Err("invalid ListObjectsV2 response")
  end
end

fn percent_byte(part :: String) -> Bool do
  case Bytes.from_hex(String.slice(part, 0, 2)) do
    Ok(byte) -> Bytes.length(byte) == 1
    Err(_) -> false
  end
end

fn decoded_hex(part :: String) -> String do
  let byte = String.slice(part, 0, 2)
  let rest = String.slice(part, 2, String.length(part))
  "#{byte}#{Bytes.to_hex(Bytes.from_utf8(rest))}"
end

fn decode_key(encoded :: String) -> Result<String, String> do
  # S3 may encode spaces as either + or %20, and encodes literal + as %2B.
  let encoded = String.replace(encoded, "+", " ")
  case String.split(encoded, "%") do
    first :: rest ->
      if encoded == ""
        || String.contains(encoded, "<")
        || String.contains(encoded, "&")
        || !List.all(rest, percent_byte) do
        return Err("invalid URL encoding in ListObjectsV2 response")
      end
      let hex = Bytes.to_hex(Bytes.from_utf8(first)) <> String.join(List.map(rest, decoded_hex), "")
      let bytes = Bytes.from_hex(hex)?
      Bytes.to_utf8(bytes)
    _ -> Err("invalid URL encoding in ListObjectsV2 response")
  end
end

fn parse_parts(parts :: List<String>, keys :: List<String>) -> Result<List<String>, String> do
  case parts do
    [] -> Ok(keys)
    part :: rest ->
      case String.split(part, "</Contents>") do
        [object, _] ->
          let key = decode_key(tag_value(object, "Key")?)?
          parse_parts(rest, List.append(keys, key))
        _ -> Err("invalid ListObjectsV2 response")
      end
  end
end

pub fn parse_list_page(xml :: String) -> Result<ListPage, String> do
  let text = String.trim(xml)
  if !String.contains(text, "<ListBucketResult")
    || !String.ends_with(text, "</ListBucketResult>") do
    return Err("invalid ListObjectsV2 response")
  end
  if tag_value(text, "EncodingType")? != "url" do
    return Err("invalid ListObjectsV2 response")
  end
  let truncated = case tag_value(text, "IsTruncated")? do
    "true" -> true
    "false" -> false
    _ -> return Err("invalid ListObjectsV2 response")
  end
  let parts = String.split(text, "<Contents>")
  let keys = parse_parts(List.drop(parts, 1), [])?
  if String.to_int(tag_value(text, "KeyCount")?) != Some(List.length(keys)) do
    return Err("invalid ListObjectsV2 response")
  end
  Ok(ListPage { keys: keys, truncated: truncated })
end
