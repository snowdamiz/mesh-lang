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

pub fn adjust(reading :: Reading,
  choice :: Choice,
  pair :: (Int, Bool)) -> (Reading, Choice, (Int, Bool)) do
  case choice do
    Waiting ->
      let next = reading.amount + 1
      (Reading { amount: next, ready: reading.ready, sample: reading.sample },
        Count(reading.amount),
        pair)
    Count(n) ->
      let next = reading.amount + n
      (Reading { amount: next, ready: reading.ready, sample: reading.sample },
        Flag(reading.ready),
        (reading.amount, reading.ready))
    Flag(active) -> (Reading { amount: reading.amount, ready: active, sample: reading.sample },
      Waiting,
      pair)
  end
end

fn choose(ready :: Bool, sample :: (Int, Bool)) -> Choice do
  let (n, active) = sample
  if ready do
    Count(n)
  else
    Flag(active)
  end
end

pub fn choose_for_test(ready :: Bool, sample :: (Int, Bool)) -> Choice do
  choose(ready, sample)
end
