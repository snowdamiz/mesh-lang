from Swatches import Swatch, sample_swatch

fn summarize(swatch :: Swatch) -> String do
  case swatch do
    Painted(shade) -> do
      let shades = [shade]
      let copy = List.head(shades)
      case Some(copy) do
        Some(value) -> "${inspect(value)}:${value == shade}"
        None -> "missing"
      end
    end
    Blank -> "blank"
  end
end

fn same_shade(left :: Swatch, right :: Swatch) -> Bool do
  case left do
    Painted(a) -> do
      case right do
        Painted(b) -> a == b
        Blank -> false
      end
    end
    Blank -> false
  end
end

fn main() do
  println(summarize(sample_swatch(0)))
  println(summarize(sample_swatch(1)))
  println(summarize(sample_swatch(2)))
  println("${same_shade(sample_swatch(2), sample_swatch(2))}")
  println("${same_shade(sample_swatch(1), sample_swatch(2))}")
end
