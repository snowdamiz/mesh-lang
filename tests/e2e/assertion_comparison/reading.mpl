pub struct Reading do
  sample :: Int
  channel :: Int
end deriving(Eq)

pub type SampleState do
  Waiting
  Recorded(Reading)
end deriving(Eq)

pub struct Label do
  name :: String
end deriving(Display)

pub fn reading(sample :: Int, channel :: Int) -> Reading do
  Reading { sample: sample, channel: channel }
end
