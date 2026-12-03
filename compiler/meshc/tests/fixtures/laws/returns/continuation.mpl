fn helper(value :: Int, flag :: Bool) -> Int do
  if flag do
    return value + 10
  end
  value - 1
end

fn alternate(value :: Int, flag :: Bool) -> Int do
  if flag do
    return value + 10
  end
  value - 1
end

pub fn choose(x :: Int, a :: Bool, b :: Bool) -> Int do
  let saved = x + 1
  if a do
    let saved = x + 2
    if b do
      return helper(saved, true)
    end
  else
    if b do
      return helper(saved, false)
    end
  end
  case x do
    0 when a -> return 20
    0 when !b -> return 30
    saved when saved > 0 && !a -> return saved + 40
    _ -> ()
  end
  helper(saved, true) + 89
end
