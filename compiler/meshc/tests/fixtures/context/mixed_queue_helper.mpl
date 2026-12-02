pub struct Marker do
  value :: Int
end

fn make_queue(marker :: Marker) -> Queue<Int> do
  Queue.push(Queue.new(), marker.value)
end

fn count_queue(values :: Queue<Int>) -> Int = Queue.size(values)

pub fn target(value :: Int) -> Int do
  count_queue(make_queue(Marker { value: value }))
end
