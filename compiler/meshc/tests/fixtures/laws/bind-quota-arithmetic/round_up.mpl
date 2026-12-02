pub fn round_up(value :: Int, unit :: Int) -> Int do
  if value <= 0 || unit <= 0 do
    0
  else
    1 + (value - 1) / unit
  end
end
