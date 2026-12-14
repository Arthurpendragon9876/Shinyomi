' Runs shinyomi.exe without a console window. Argument: open (default) or serve.
Set shell = CreateObject("WScript.Shell")
folder = Left(WScript.ScriptFullName, InStrRev(WScript.ScriptFullName, "\"))
verb = "open"
If WScript.Arguments.Count > 0 Then verb = WScript.Arguments(0)
shell.Run """" & folder & "shinyomi.exe"" " & verb, 0, False
