fn copy_file(input :: String, output :: String, extent :: Int, exact :: Bool) -> Bool ! String do
  let cold = File.binary_source_v1(input, extent) ?
  let reader = File.open_reader_v1(cold) ?
  let writer = if exact do
    File.open_exact_binary_writer_v1(output, extent) ?
  else
    File.open_binary_writer_v1(output, extent) ?
  end
  while true do
    case File.reader_read_v1(reader) ? do
      Some(chunk) -> File.writer_write_v1(writer, chunk) ?
      None -> break
    end
  end
  let read = File.reader_finish_v1(reader) ?
  let written = File.writer_finish_v1(writer) ?
  println("counts #{read} #{written}")
  Ok(read == written)
end

fn abandon() -> Bool ! String do
  let source = File.binary_source_v1("input.bin", 25165824) ?
  let reader = File.open_reader_v1(source) ?
  let _ = File.reader_read_v1(reader) ?
  Ok(true)
end

actor ordinary_copy() do
  case copy_file("input.bin", "output.bin", 25165824, true) do
    Ok(true) -> println("large complete")
    Err(error) -> panic(error)
    _ -> panic("count mismatch")
  end
  case copy_file("empty.bin", "empty-out.bin", 4096, false) do
    Ok(true) -> println("empty complete")
    Err(error) -> panic(error)
    _ -> panic("count mismatch")
  end
  case abandon() do
    Ok(true) -> println("scope complete")
    Err(error) -> panic(error)
    _ -> panic("abandon failed")
  end
end

actor independent() do
  Timer.sleep(2)
  println("independent actor progressed")
end

fn main() do
  spawn(ordinary_copy)
  spawn(independent)
end
