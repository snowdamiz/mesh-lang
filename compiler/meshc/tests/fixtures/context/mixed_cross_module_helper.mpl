from Shapes import Reading

fn local(reading :: Reading) -> Int = reading.value

pub fn target(value :: Int) -> Int do
  local(Reading { value: value })
end
