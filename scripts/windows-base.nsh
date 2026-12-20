; A same-version reinstall may leave files from the CUDA edition. Revoke the
; app-owned manifest before replacing the EXE, without deleting foreign DLLs.
!macro NSIS_HOOK_PREINSTALL
  IfFileExists "$INSTDIR\meetup-cuda-dlls.txt" 0 +4
  Delete "$INSTDIR\meetup-cuda-dlls.txt"
  IfFileExists "$INSTDIR\meetup-cuda-dlls.txt" 0 +2
  Abort "Cannot deactivate the previous meetup CUDA runtime. Close meetup and retry."
!macroend
