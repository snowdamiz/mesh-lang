from ContextText import EmailContent, Archive, email_content, archive, status

test("compiled contextual String and Result") do
  case email_content("hello") do
    Ok(content) ->
      assert_eq(content.subject, "hello")
      assert_eq(content.body, "body")
    Err(_) -> assert(false)
  end
  case email_content("") do
    Ok(_) -> assert(false)
    Err(message) -> assert_eq(message, "empty subject")
  end
end

test("compiled contextual collection and Result fields") do
  let content = EmailContent { subject: "hello", body: "body" }
  let value = Archive {
    messages: [content],
    labels: Set.new(),
    metadata: Map.new(),
    latest: Some(content),
    bytes: Bytes.from_utf8("body")
  }
  let saved = archive(value)
  assert_eq(List.length(saved.messages), 1)
  assert_eq(Set.size(saved.labels), 0)
  assert_eq(Map.size(saved.metadata), 0)
  assert_eq(Bytes.length(saved.bytes), 4)
  case saved.latest do
    Some(message) -> assert_eq(message.subject, "hello")
    None -> assert(false)
  end
  case status(true) do
    Ok(marker) -> assert_eq(marker.value, 1)
    Err(_) -> assert(false)
  end
  case status(false) do
    Ok(_) -> assert(false)
    Err(flag) -> assert_eq(flag, false)
  end
end
