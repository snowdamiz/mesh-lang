pub struct EmailContent do
  subject :: String
  body :: String
end

pub fn email_content(subject :: String) -> Result<EmailContent, String> do
  if subject == "" do
    Err("empty subject")
  else
    Ok(EmailContent { subject: subject, body: "body" })
  end
end

pub struct Archive do
  messages :: List<EmailContent>
  labels :: Set<String>
  metadata :: Map<String, String>
  latest :: Option<EmailContent>
  bytes :: Bytes
end

pub fn archive(value :: Archive) -> Archive do
  value
end

pub struct Marker do
  value :: Int
end

pub fn status(ready :: Bool) -> Result<Marker, Bool> do
  if ready do
    Ok(Marker { value: 1 })
  else
    Err(false)
  end
end
