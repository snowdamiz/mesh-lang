" Laws use the Mesh lexical grammar, but a separate filetype keeps the
" ordinary .mpl LSP from parsing standalone law files as programs.
if exists('b:current_syntax')
  finish
endif
runtime! syntax/mesh.vim
let b:current_syntax = 'meshlaw'
