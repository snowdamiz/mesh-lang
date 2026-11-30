augroup mesh_filetype_detect
  autocmd!
  autocmd BufNewFile,BufRead *.mpl set filetype=mesh
  autocmd BufNewFile,BufRead *.law set filetype=meshlaw
augroup END
