pub struct Reading do
  amount :: Int
  ready :: Bool
  sample :: (Int, Bool)
end

pub type Choice do
  Waiting
  Count(value :: Int)
  Flag(active :: Bool)
end deriving(Eq, Debug)

struct HiddenRecord do
  amount :: Int
end

pub type UnselectedChoice do
  Unselected
end

pub fn helper() -> Int = 2

pub fn adjust(reading :: Reading,
  choice :: Choice,
  pair :: (Int, Bool)) -> (Reading, Choice, (Int, Bool)) do
  case choice do
    Waiting -> (Reading {
        amount: reading.amount + 1,
        ready: reading.ready,
        sample: reading.sample
      },
      Count(reading.amount),
      pair)
    Count(n) -> (Reading {
        amount: reading.amount + n,
        ready: reading.ready,
        sample: reading.sample
      },
      Flag(reading.ready),
      (reading.amount, reading.ready))
    Flag(active) -> (Reading { amount: reading.amount, ready: active, sample: reading.sample },
      Waiting,
      pair)
  end
end
