import { buildProgram, type AppleScriptProgram } from "./program.js";

export interface CreateSheetOptions {
  docRef: string;
  sheetName: string;
  tableName: string;
  /** Empty string means "leave Numbers' default". */
  rowCount: string;
  columnCount: string;
  headerRowCount: string;
  headerColumnCount: string;
  footerRowCount: string;
}

export function createSheetProgram(options: CreateSheetOptions): AppleScriptProgram {
  return {
    script: buildProgram(String.raw`on run argv
	set docRef to item 1 of argv
	set sheetName to item 2 of argv
	set tableName to item 3 of argv
	set rowCountArg to item 4 of argv
	set columnCountArg to item 5 of argv
	set headerRowsArg to item 6 of argv
	set headerColsArg to item 7 of argv
	set footerRowsArg to item 8 of argv
	set docId to my resolveDocRef(docRef)
	tell application id "com.apple.Numbers"
		tell document id docId
			repeat with i from 1 to count of sheets
				set n to (name of sheet i) as text
				if n is sheetName then error ("SHEET_ALREADY_EXISTS|A sheet named " & quote & sheetName & quote & " already exists. Choose another name.")
			end repeat
			set s to (make new sheet at end of sheets with properties {name:sheetName})
			set si to count of sheets
		end tell
		set tableJson to "null"
		set tCount to count of tables of s
		if tCount > 0 then
			set t to table 1 of s
			if tableName is not "" then set name of t to tableName
			if rowCountArg is not "" then
				set targetRows to (rowCountArg as integer)
				set targetCols to (columnCountArg as integer)
				set targetHR to (headerRowsArg as integer)
				set targetHC to (headerColsArg as integer)
				set targetFR to (footerRowsArg as integer)
				set row count of t to targetRows
				set column count of t to targetCols
				set header row count of t to targetHR
				set header column count of t to targetHC
				set footer row count of t to targetFR
			end if
			set tableJson to my tableMetaJSON(t, 1)
		else if rowCountArg is not "" then
			error "NO_DEFAULT_TABLE|Numbers created the sheet without a default table, so table dimensions could not be applied."
		end if
		set frag to "{" & (my jKey("document_id")) & (my jsonString(docId)) & ","
		set frag to frag & (my jKey("sheet_index")) & (si as text) & ","
		set frag to frag & (my jKey("sheet_name")) & (my jsonString(sheetName)) & ","
		set frag to frag & (my jKey("table")) & tableJson
		return frag & "}"
	end tell
end run`),
    args: [
      options.docRef,
      options.sheetName,
      options.tableName,
      options.rowCount,
      options.columnCount,
      options.headerRowCount,
      options.headerColumnCount,
      options.footerRowCount,
    ],
  };
}

export function renameSheetProgram(docRef: string, sheetName: string, newName: string): AppleScriptProgram {
  return {
    script: buildProgram(String.raw`on run argv
	set docRef to item 1 of argv
	set sheetName to item 2 of argv
	set newName to item 3 of argv
	set docId to my resolveDocRef(docRef)
	set si to my resolveSheetIndex(docId, sheetName)
	tell application id "com.apple.Numbers"
		set d to document id docId
		set s to sheet si of d
		set oldName to (name of s) as text
		if newName is oldName then
			set renamed to false
		else
			repeat with i from 1 to count of sheets of d
				if i is not si then
					if ((name of sheet i of d) as text) is newName then error ("SHEET_ALREADY_EXISTS|A sheet named " & quote & newName & quote & " already exists.")
				end if
			end repeat
			set name of s to newName
			set renamed to true
		end if
		return "{" & (my jKey("document_id")) & (my jsonString(docId)) & "," & (my jKey("old_name")) & (my jsonString(oldName)) & "," & (my jKey("new_name")) & (my jsonString(newName)) & "," & (my jKey("renamed")) & (my jsonBool(renamed)) & "}"
	end tell
end run`),
    args: [docRef, sheetName, newName],
  };
}

export function deleteSheetProgram(docRef: string, sheetName: string): AppleScriptProgram {
  return {
    script: buildProgram(String.raw`on run argv
	set docRef to item 1 of argv
	set sheetName to item 2 of argv
	set docId to my resolveDocRef(docRef)
	set si to my resolveSheetIndex(docId, sheetName)
	tell application id "com.apple.Numbers"
		set d to document id docId
		set sheetCount to count of sheets of d
		if sheetCount <= 1 then error "LAST_SHEET|Cannot delete the only sheet in a document."
		set s to sheet si of d
		set actualName to (name of s) as text
		set tableParts to {}
		repeat with ti from 1 to count of tables of s
			set end of tableParts to my jsonString((name of table ti of s) as text)
		end repeat
		set tableCount to count of tables of s
		delete s
		set remainingParts to {}
		repeat with i from 1 to count of sheets of d
			set end of remainingParts to my jsonString((name of sheet i of d) as text)
		end repeat
		set deletedFrag to "{" & (my jKey("index")) & (si as text) & "," & (my jKey("name")) & (my jsonString(actualName)) & "," & (my jKey("table_count")) & (tableCount as text) & "," & (my jKey("tables")) & "[" & (my joinText(tableParts, ",")) & "]" & "}"
		return "{" & (my jKey("document_id")) & (my jsonString(docId)) & "," & (my jKey("deleted_sheet")) & deletedFrag & "," & (my jKey("remaining_sheets")) & "[" & (my joinText(remainingParts, ",")) & "]}"
	end tell
end run`),
    args: [docRef, sheetName],
  };
}
