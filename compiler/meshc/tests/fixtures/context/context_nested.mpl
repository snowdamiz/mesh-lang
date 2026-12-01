pub type Selection do
  Neither(value :: Int)
  FirstOnly(value :: Int)
  LastOnly(value :: Int)
  Both(value :: Int)
end deriving(Eq, Debug)

pub fn choose_reading(enabled :: Bool, amount :: Int, ready :: Bool) -> Selection do
  if enabled do
    if ready do
      Both(amount)
    else
      FirstOnly(amount)
    end
  else
    if ready do
      LastOnly(amount)
    else
      Neither(amount)
    end
  end
end
