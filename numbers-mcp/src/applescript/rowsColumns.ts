import { buildProgram, type AppleScriptProgram } from "./program.js";

export function addRowsProgram(
  docRef: string,
  sheetRef: string,
  tableRef: string,
  count: number,
  atRow: number | null,
  where: "above" | "below",
): AppleScriptProgram {
  return {
    script: buildProgram(String.raw`on run argv
	set docRef to item 1 of argv
	set sheetRef to item 2 of argv
	set tableRef to item 3 of argv
	set countVal to (item 4 of argv) as integer
	set atRowText to item 5 of argv
	set whereName to item 6 of argv
	set refs to my resolveTable(docRef, sheetRef, tableRef)
	set docId to item 1 of refs
	set sheetIdx to item 2 of refs
	set tableIdx to item 3 of refs
	tell application id "com.apple.Numbers"
		set s to sheet sheetIdx of document id docId
		set t to table tableIdx of s
		set beforeRows to row count of t
		if atRowText is "" then
			set row count of t to beforeRows + countVal
			set atRowJson to "null"
		else
			set atRow to (atRowText as integer)
			if atRow < 1 or atRow > beforeRows then error ("ROW_OUT_OF_BOUNDS|Row " & atRow & " is outside the table bounds (1.." & beforeRows & ").")
			repeat with i from 1 to countVal
				if whereName is "above" then
					add row above row atRow of t
				else
					add row below row atRow of t
				end if
			end repeat
			set atRowJson to atRow as text
		end if
		set frag to "{" & (my jKey("document_id")) & (my jsonString(docId)) & ","
		set frag to frag & (my jKey("sheet")) & (my jsonString((name of s) as text)) & ","
		set frag to frag & (my jKey("inserted_rows")) & (countVal as text) & ","
		set frag to frag & (my jKey("at_row")) & atRowJson & ","
		set frag to frag & (my jKey("position")) & (my jsonString(whereName)) & ","
		set frag to frag & (my jKey("table")) & (my tableMetaJSON(t, tableIdx))
		return frag & "}"
	end tell
end run`),
    args: [docRef, sheetRef, tableRef, String(count), atRow === null ? "" : String(atRow), where],
  };
}

export function addColumnsProgram(
  docRef: string,
  sheetRef: string,
  tableRef: string,
  count: number,
  atColumn: number | null,
  where: "before" | "after",
): AppleScriptProgram {
  return {
    script: buildProgram(String.raw`on run argv
	set docRef to item 1 of argv
	set sheetRef to item 2 of argv
	set tableRef to item 3 of argv
	set countVal to (item 4 of argv) as integer
	set atColText to item 5 of argv
	set whereName to item 6 of argv
	set refs to my resolveTable(docRef, sheetRef, tableRef)
	set docId to item 1 of refs
	set sheetIdx to item 2 of refs
	set tableIdx to item 3 of refs
	tell application id "com.apple.Numbers"
		set s to sheet sheetIdx of document id docId
		set t to table tableIdx of s
		set beforeCols to column count of t
		if atColText is "" then
			set column count of t to beforeCols + countVal
			set atColJson to "null"
		else
			set atCol to (atColText as integer)
			if atCol < 1 or atCol > beforeCols then error ("COLUMN_OUT_OF_BOUNDS|Column " & atCol & " is outside the table bounds (1.." & beforeCols & ").")
			repeat with i from 1 to countVal
				if whereName is "before" then
					add column before column atCol of t
				else
					add column after column atCol of t
				end if
			end repeat
			set atColJson to atCol as text
		end if
		set frag to "{" & (my jKey("document_id")) & (my jsonString(docId)) & ","
		set frag to frag & (my jKey("sheet")) & (my jsonString((name of s) as text)) & ","
		set frag to frag & (my jKey("inserted_columns")) & (countVal as text) & ","
		set frag to frag & (my jKey("at_column")) & atColJson & ","
		set frag to frag & (my jKey("position")) & (my jsonString(whereName)) & ","
		set frag to frag & (my jKey("table")) & (my tableMetaJSON(t, tableIdx))
		return frag & "}"
	end tell
end run`),
    args: [docRef, sheetRef, tableRef, String(count), atColumn === null ? "" : String(atColumn), where],
  };
}

export function removeRowsProgram(
  docRef: string,
  sheetRef: string,
  tableRef: string,
  startRow: number,
  count: number,
): AppleScriptProgram {
  return {
    script: buildProgram(String.raw`on run argv
	set docRef to item 1 of argv
	set sheetRef to item 2 of argv
	set tableRef to item 3 of argv
	set startRow to (item 4 of argv) as integer
	set countVal to (item 5 of argv) as integer
	set refs to my resolveTable(docRef, sheetRef, tableRef)
	set docId to item 1 of refs
	set sheetIdx to item 2 of refs
	set tableIdx to item 3 of refs
	tell application id "com.apple.Numbers"
		set s to sheet sheetIdx of document id docId
		set t to table tableIdx of s
		set beforeRows to row count of t
		if startRow < 1 or countVal < 1 or (startRow + countVal - 1) > beforeRows then
			error ("ROW_OUT_OF_BOUNDS|Cannot remove rows " & startRow & ".." & (startRow + countVal - 1) & " from a table with " & beforeRows & " rows.")
		end if
		if (beforeRows - countVal) < 1 then
			error ("LAST_ROW|Cannot remove all rows from a table. At least one row must remain.")
		end if
		repeat with i from 1 to countVal
			remove row startRow of t
		end repeat
		set frag to "{" & (my jKey("document_id")) & (my jsonString(docId)) & ","
		set frag to frag & (my jKey("sheet")) & (my jsonString((name of s) as text)) & ","
		set frag to frag & (my jKey("removed_rows")) & "{" & (my jKey("start")) & (startRow as text) & "," & (my jKey("count")) & (countVal as text) & "},"
		set frag to frag & (my jKey("table")) & (my tableMetaJSON(t, tableIdx))
		return frag & "}"
	end tell
end run`),
    args: [docRef, sheetRef, tableRef, String(startRow), String(count)],
  };
}

export function removeColumnsProgram(
  docRef: string,
  sheetRef: string,
  tableRef: string,
  startColumn: number,
  count: number,
): AppleScriptProgram {
  return {
    script: buildProgram(String.raw`on run argv
	set docRef to item 1 of argv
	set sheetRef to item 2 of argv
	set tableRef to item 3 of argv
	set startCol to (item 4 of argv) as integer
	set countVal to (item 5 of argv) as integer
	set refs to my resolveTable(docRef, sheetRef, tableRef)
	set docId to item 1 of refs
	set sheetIdx to item 2 of refs
	set tableIdx to item 3 of refs
	tell application id "com.apple.Numbers"
		set s to sheet sheetIdx of document id docId
		set t to table tableIdx of s
		set beforeCols to column count of t
		if startCol < 1 or countVal < 1 or (startCol + countVal - 1) > beforeCols then
			error ("COLUMN_OUT_OF_BOUNDS|Cannot remove columns " & startCol & ".." & (startCol + countVal - 1) & " from a table with " & beforeCols & " columns.")
		end if
		if (beforeCols - countVal) < 1 then
			error ("LAST_COLUMN|Cannot remove all columns from a table. At least one column must remain.")
		end if
		repeat with i from 1 to countVal
			remove column startCol of t
		end repeat
		set frag to "{" & (my jKey("document_id")) & (my jsonString(docId)) & ","
		set frag to frag & (my jKey("sheet")) & (my jsonString((name of s) as text)) & ","
		set frag to frag & (my jKey("removed_columns")) & "{" & (my jKey("start")) & (startCol as text) & "," & (my jKey("count")) & (countVal as text) & "},"
		set frag to frag & (my jKey("table")) & (my tableMetaJSON(t, tableIdx))
		return frag & "}"
	end tell
end run`),
    args: [docRef, sheetRef, tableRef, String(startColumn), String(count)],
  };
}
