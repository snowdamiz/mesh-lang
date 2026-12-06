fn run() -> Int!String do
  let fifo = Channel.bounded(4, :reject_newest)?
  let first_status = Channel.try_send(fifo, 10)?
  let second_status = Channel.try_send(fifo, 20)?
  println("fifo_status=#{first_status},#{second_status}")
  println("fifo_depth=#{Channel.depth(fifo)},#{Channel.byte_depth(fifo)},#{Channel.dropped(fifo)}")
  let first = Channel.recv(fifo, 0)?
  let second = Channel.recv(fifo, 0)?
  println("fifo_out=#{first},#{second}")
  println("fifo_after=#{Channel.depth(fifo)},#{Channel.dropped(fifo)}")

  let latest = Channel.bounded(3, :latest_only)?
  let _ = Channel.try_send(latest, "x")?
  let _ = Channel.try_send(latest, "y")?
  let _ = Channel.try_send(latest, "z")?
  println("latest_depth=#{Channel.depth(latest)},#{Channel.byte_depth(latest)},#{Channel.dropped(latest)}")
  let timeout = Duration.millis(10)?
  let value = Channel.recv(latest, timeout)?
  println("latest_out=#{value}")
  println("latest_after=#{Channel.depth(latest)},#{Channel.byte_depth(latest)},#{Channel.dropped(latest)}")
  Ok(0)
end

fn main() do
  case run() do
    Ok(_) -> println("done")
    Err(e) -> println("err=#{e}")
  end
end
