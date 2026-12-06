import File

fn show_rb(label :: String, r :: Result<Bytes, String>) do
  case r do
    Ok(b) -> println("#{label}:ok:#{Bytes.to_hex(b)}")
    Err(e) -> println("#{label}:err:#{e}")
  end
end

fn show_wb(label :: String, r :: Result<Unit, String>) do
  case r do
    Ok(_) -> println("#{label}:ok")
    Err(e) -> println("#{label}:err:#{e}")
  end
end

fn main() do
  show_rb("min_valid", File.read_bytes("sample.bin", 0, 1))

  show_rb("r_len0", File.read_bytes("sample.bin", 0, 0))

  let empty = Bytes.empty()
  show_wb("w_empty", File.write_bytes("should_not_create.bin", 0, empty, false))
end
