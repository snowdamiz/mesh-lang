import File

fn must_hex(s :: String) -> Bytes do
  case Bytes.from_hex(s) do
    Ok(b) -> b
    Err(_) -> panic("bad hex fixture")
  end
end

fn read_all_hex(path :: String) -> String do
  case File.read_bytes(path, 0, 64) do
    Ok(b) -> Bytes.to_hex(b)
    Err(e) -> "ERR:" <> e
  end
end

fn file_sz(path :: String) -> Int do
  case File.size(path) do
    Ok(n) -> n
    Err(_) -> -1
  end
end

fn main() do
  let _ = File.write_bytes("w.bin", 0, must_hex("010203"), true)
  println("init:#{read_all_hex("w.bin")}:sz=#{file_sz("w.bin")}")

  let _ = File.write_bytes("w.bin", 1, must_hex("09"), false)
  println("patch:#{read_all_hex("w.bin")}:sz=#{file_sz("w.bin")}")

  let _ = File.write_bytes("w.bin", 4, must_hex("05"), false)
  println("gap:#{read_all_hex("w.bin")}:sz=#{file_sz("w.bin")}")

  case File.write_bytes("w.bin", 1, must_hex("aa"), true) do
    Ok(_) -> println("bad_trunc_off1:ok")
    Err(e) -> println("bad_trunc_off1:err:#{e}|still:#{read_all_hex("w.bin")}")
  end

  case File.write_bytes("w.bin", 0, Bytes.empty(), true) do
    Ok(_) -> println("bad_trunc_empty:ok")
    Err(e) -> println("bad_trunc_empty:err:#{e}|still:#{read_all_hex("w.bin")}")
  end

  let _ = File.write_bytes("w.bin", 0, must_hex("aabb"), true)
  println("trunc0:#{read_all_hex("w.bin")}:sz=#{file_sz("w.bin")}")

  let _ = File.write("w2.bin", "temp")
  let _ = File.write("w2.bin", "")
  println("empty_via_write:sz=#{file_sz("w2.bin")}")
end
