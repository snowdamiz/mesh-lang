pub struct CheckedList do
  bytes :: List<Int>
  size :: Int
end

pub fn guarded(src :: CheckedList, at :: Int) -> Int do
  if at < 0 || at >= List.length(src.bytes) do
    -1
  else
    List.get(src.bytes, at)
  end
end

pub fn eager(src :: CheckedList, at :: Int) -> Int do
  let ignored = List.get(src.bytes, at)
  -1
end
