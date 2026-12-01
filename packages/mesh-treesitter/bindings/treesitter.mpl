@native("mesh_treesitter_parse_v1")
pub fn parse(source :: Bytes,
  language :: Int,
  max_input :: Int,
  max_depth :: Int,
  max_nodes :: Int,
  max_output :: Int,
  timeout_ms :: Int) -> Bytes!String
