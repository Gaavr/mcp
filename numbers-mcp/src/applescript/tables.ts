import { buildProgram, type AppleScriptProgram } from "./program.js";

export function renameTableProgram(
  docRef: string,
  sheetRef: string,
  tableRef: string,
  newName: string,
): AppleScriptProgram {
  return {
    script: buildProgram(String.raw`on run argv
	set docRef to item 1 of argv
	set sheetRef to item 2 of argv
	set tableRef to item 3 of argv
	set newName to item 4 of argv
	set refs to my resolveTable(docRef, sheetRef, tableRef)
	set docId to item 1 of refs
	set sheetIdx to item 2 of refs
	set tableIdx to item 3 of refs
	tell application id "com.apple.Numbers"
		set s to sheet sheetIdx of document id docId
		set t to table tableIdx of s
		set oldName to (name of t) as text
		if newName is oldName then
			set renamed to false
		else
			repeat with i from 1 to count of tables of s
				if i is not tableIdx then
					if ((name of table i of s) as text) is newName then error ("TABLE_ALREADY_EXISTS|A table named " & quote & newName & quote & " already exists on this sheet.")
				end if
			end repeat
			set name of t to newName
			set renamed to true
		end if
		set tableJson to my tableMetaJSON(t, tableIdx)
		return "{" & (my jKey("document_id")) & (my jsonString(docId)) & "," & (my jKey("sheet")) & (my jsonString((name of s) as text)) & "," & (my jKey("old_name")) & (my jsonString(oldName)) & "," & (my jKey("renamed")) & (my jsonBool(renamed)) & "," & (my jKey("table")) & tableJson & "}"
	end tell
end run`),
    args: [docRef, sheetRef, tableRef, newName],
  };
}

export interface UpdateTableOptions {
  docRef: string;
  sheetRef: string;
  tableRef: string;
  /** Empty string means keep the current name. */
  newName: string;
  targetRowCount: string;
  targetColumnCount: string;
  targetHeaderRowCount: string;
  targetHeaderColumnCount: string;
  targetFooterRowCount: string;
}

export function updateTableProgram(options: UpdateTableOptions): AppleScriptProgram {
  return {
    script: buildProgram(String.raw`on run argv
	set docRef to item 1 of argv
	set sheetRef to item 2 of argv
	set tableRef to item 3 of argv
	set newName to item 4 of argv
	set targetRows to (item 5 of argv) as integer
	set targetCols to (item 6 of argv) as integer
	set targetHR to (item 7 of argv) as integer
	set targetHC to (item 8 of argv) as integer
	set targetFR to (item 9 of argv) as integer
	set refs to my resolveTable(docRef, sheetRef, tableRef)
	set docId to item 1 of refs
	set sheetIdx to item 2 of refs
	set tableIdx to item 3 of refs
	tell application id "com.apple.Numbers"
		set s to sheet sheetIdx of document id docId
		set t to table tableIdx of s
		if newName is not "" and newName is not ((name of t) as text) then
			repeat with i from 1 to count of tables of s
				if i is not tableIdx then
					if ((name of table i of s) as text) is newName then error ("TABLE_ALREADY_EXISTS|A table named " & quote & newName & quote & " already exists on this sheet.")
				end if
			end repeat
			set name of t to newName
		end if
		set curRows to row count of t
		set curCols to column count of t
		if targetRows > curRows then
			set row count of t to targetRows
			set header row count of t to targetHR
			set footer row count of t to targetFR
		else if targetRows < curRows then
			set header row count of t to targetHR
			set footer row count of t to targetFR
			set row count of t to targetRows
		else
			set header row count of t to targetHR
			set footer row count of t to targetFR
		end if
		if targetCols > curCols then
			set column count of t to targetCols
			set header column count of t to targetHC
		else if targetCols < curCols then
			set header column count of t to targetHC
			set column count of t to targetCols
		else
			set header column count of t to targetHC
		end if
		set tableJson to my tableMetaJSON(t, tableIdx)
		return "{" & (my jKey("document_id")) & (my jsonString(docId)) & "," & (my jKey("sheet")) & (my jsonString((name of s) as text)) & "," & (my jKey("table")) & tableJson & "}"
	end tell
end run`),
    args: [
      options.docRef,
      options.sheetRef,
      options.tableRef,
      options.newName,
      options.targetRowCount,
      options.targetColumnCount,
      options.targetHeaderRowCount,
      options.targetHeaderColumnCount,
      options.targetFooterRowCount,
    ],
  };
}
