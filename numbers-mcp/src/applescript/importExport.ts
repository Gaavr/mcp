import { buildProgram, type AppleScriptProgram } from "./program.js";

export type ExportFormat = "csv" | "xlsx";

export function exportDocumentProgram(
  docRef: string,
  stagingPath: string,
  format: ExportFormat,
): AppleScriptProgram {
  return {
    script: buildProgram(String.raw`on run argv
	set docRef to item 1 of argv
	set exportPath to item 2 of argv
	set formatName to item 3 of argv
	set docId to my resolveDocRef(docRef)
	tell application id "com.apple.Numbers"
		set d to document id docId
		if formatName is "csv" then
			export d to (POSIX file exportPath) as CSV
		else if formatName is "xlsx" then
			export d to (POSIX file exportPath) as Microsoft Excel
		else
			error ("UNSUPPORTED_FORMAT|Unsupported export format: " & formatName)
		end if
		return "{" & (my jKey("document_id")) & (my jsonString(docId)) & "," & (my jKey("format")) & (my jsonString(formatName)) & "," & (my jKey("staged")) & "true}"
	end tell
end run`),
    args: [docRef, stagingPath, format],
  };
}
