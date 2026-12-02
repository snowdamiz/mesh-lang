pub struct EmailContent do
  subject :: String
  body :: String
end

fn valid_slot_value(value :: String) -> Bool do
  value != ""
    && !String.contains(value, "\r")
    && !String.contains(value, "\n")
    && !String.contains(value, "\0")
end

pub fn email_content(rendered :: String) -> Result<EmailContent, String> do
  case String.split(rendered, "\n\n") do
    header :: body_parts ->
      if !String.starts_with(header, "Subject: ") do
        return Err("invalid email template")
      end
      let subject = String.slice(header, 9, String.length(header))
      let body = String.join(body_parts, "\n\n")
      if valid_slot_value(subject) && String.trim(subject) != "" && String.trim(body) != "" do
        Ok(EmailContent { subject: subject, body: body })
      else
        Err("invalid email template")
      end
    [] -> Err("empty email template")
  end
end
