from Shades import Shade

pub type Swatch do
  Painted(Shade)
  Blank
end deriving(Eq, Debug)

pub fn sample_swatch(kind :: Int) -> Swatch do
  case kind do
    0 -> Blank
    1 -> Painted(Pale)
    _ -> Painted(Deep(7))
  end
end
