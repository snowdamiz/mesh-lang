pub struct Reading do
  amount :: Int
end

pub type Choice do
  Waiting
  Count(value :: Int)
end deriving(Eq, Debug)

pub fn eligible(enabled :: Bool, reading :: Reading, approved :: Bool) -> Bool do
  if enabled do
    if approved do
      let amount = reading.amount
      amount >= 0
    else
      false
    end
  else
    false
  end
end

pub fn select(enabled :: Bool, reading :: Reading, approved :: Bool) -> (Reading, Choice) do
  if enabled do
    if approved do
      (reading, Count(reading.amount))
    else
      (reading, Waiting)
    end
  else
    (reading, Waiting)
  end
end

pub fn eligible_scalar(enabled :: Bool, n :: Int) -> Bool do
  if enabled do
    n >= 0
  else
    false
  end
end

pub fn select_scalar(enabled :: Bool, n :: Int) -> Int do
  if enabled do
    n
  else
    0
  end
end
