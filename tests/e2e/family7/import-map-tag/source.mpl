pub type ReportError do
  Unavailable
  BadInput
end

pub fn report(n :: Int) -> Result<Int, ReportError> do
  if n == 0 do
    Ok(7)
  else
    if n == 1 do Err(Unavailable) else Err(BadInput) end
  end
end
