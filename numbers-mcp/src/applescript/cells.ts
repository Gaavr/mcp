import { buildProgram, type AppleScriptProgram } from "./program.js";

export function readCellProgram(
  docRef: string,
  sheetRef: string,
  tableRef: string,
  cell: string,
  row: number,
  column: number,
): AppleScriptProgram {
  return {
    script: buildProgram(String.raw`on run argv
	set docRef to item 1 of argv
	set sheetRef to item 2 of argv
	set tableRef to item 3 of argv
	set cellAddress to item 4 of argv
	set rowIdx to (item 5 of argv) as integer
	set colIdx to (item 6 of argv) as integer
	set refs to my resolveTable(docRef, sheetRef, tableRef)
	set docId to item 1 of refs
	set sheetIdx to item 2 of refs
	set tableIdx to item 3 of refs
	tell application id "com.apple.Numbers"
		set s to sheet sheetIdx of document id docId
		set t to table tableIdx of s
		if rowIdx < 1 or colIdx < 1 or rowIdx > (row count of t) or colIdx > (column count of t) then
			error ("CELL_OUT_OF_BOUNDS|Cell " & cellAddress & " is outside the table bounds (" & (row count of t) & " rows x " & (column count of t) & " columns).")
		end if
		set c to cell cellAddress of t
		set cellValue to value of c
		set formattedValue to formatted value of c
		set cellFormula to formula of c
		set frag to "{" & (my jKey("document_id")) & (my jsonString(docId)) & ","
		set frag to frag & (my jKey("sheet")) & (my jsonString((name of s) as text)) & ","
		set frag to frag & (my jKey("table")) & (my jsonString((name of t) as text)) & ","
		set frag to frag & (my jKey("cell")) & (my jsonString(cellAddress)) & ","
		set frag to frag & (my jKey("row")) & (rowIdx as text) & ","
		set frag to frag & (my jKey("column")) & (colIdx as text) & ","
		set frag to frag & (my jKey("value")) & (my jsonCellValue(cellValue)) & ","
		set frag to frag & (my jKey("formatted_value")) & (my jsonTextOrNull(formattedValue)) & ","
		set frag to frag & (my jKey("formula")) & (my jsonTextOrNull(cellFormula))
		return frag & "}"
	end tell
end run`),
    args: [docRef, sheetRef, tableRef, cell, String(row), String(column)],
  };
}

export interface RangeProgramOptions {
  docRef: string;
  sheetRef: string;
  tableRef: string;
  range: string;
  startRow: number;
  startColumn: number;
  endRow: number;
  endColumn: number;
}

export function readRangeProgram(
  options: RangeProgramOptions & { includeFormulas: boolean; includeFormatted: boolean },
): AppleScriptProgram {
  return {
    script: buildProgram(String.raw`on run argv
	set docRef to item 1 of argv
	set sheetRef to item 2 of argv
	set tableRef to item 3 of argv
	set rangeText to item 4 of argv
	set startRow to (item 5 of argv) as integer
	set startCol to (item 6 of argv) as integer
	set endRow to (item 7 of argv) as integer
	set endCol to (item 8 of argv) as integer
	set includeFormulas to item 9 of argv
	set includeFormatted to item 10 of argv
	set refs to my resolveTable(docRef, sheetRef, tableRef)
	set docId to item 1 of refs
	set sheetIdx to item 2 of refs
	set tableIdx to item 3 of refs
	tell application id "com.apple.Numbers"
		set s to sheet sheetIdx of document id docId
		set t to table tableIdx of s
		if startRow < 1 or startCol < 1 or endRow > (row count of t) or endCol > (column count of t) then
			error ("RANGE_OUT_OF_BOUNDS|Range " & rangeText & " is outside the table bounds (" & (row count of t) & " rows x " & (column count of t) & " columns).")
		end if
		set rg to range rangeText of t
		set valuesList to value of every cell of rg
		set valuesJson to my jsonFlat(valuesList)
		set formulasJson to "null"
		if includeFormulas is "1" then set formulasJson to my jsonNullableTextFlat(formula of every cell of rg)
		set formattedJson to "null"
		if includeFormatted is "1" then set formattedJson to my jsonNullableTextFlat(formatted value of every cell of rg)
		set rowsCount to endRow - startRow + 1
		set colsCount to endCol - startCol + 1
		set frag to "{" & (my jKey("document_id")) & (my jsonString(docId)) & ","
		set frag to frag & (my jKey("sheet")) & (my jsonString((name of s) as text)) & ","
		set frag to frag & (my jKey("table")) & (my jsonString((name of t) as text)) & ","
		set frag to frag & (my jKey("range")) & (my jsonString(rangeText)) & ","
		set frag to frag & (my jKey("rows")) & (rowsCount as text) & ","
		set frag to frag & (my jKey("columns")) & (colsCount as text) & ","
		set frag to frag & (my jKey("values")) & valuesJson & ","
		set frag to frag & (my jKey("formulas")) & formulasJson & ","
		set frag to frag & (my jKey("formatted_values")) & formattedJson
		return frag & "}"
	end tell
end run`),
    args: [
      options.docRef,
      options.sheetRef,
      options.tableRef,
      options.range,
      String(options.startRow),
      String(options.startColumn),
      String(options.endRow),
      String(options.endColumn),
      options.includeFormulas ? "1" : "0",
      options.includeFormatted ? "1" : "0",
    ],
  };
}

export function writeCellProgram(
  docRef: string,
  sheetRef: string,
  tableRef: string,
  cell: string,
  row: number,
  column: number,
  token: string,
): AppleScriptProgram {
  return {
    script: buildProgram(String.raw`on run argv
	set docRef to item 1 of argv
	set sheetRef to item 2 of argv
	set tableRef to item 3 of argv
	set cellAddress to item 4 of argv
	set rowIdx to (item 5 of argv) as integer
	set colIdx to (item 6 of argv) as integer
	set cellToken to item 7 of argv
	set refs to my resolveTable(docRef, sheetRef, tableRef)
	set docId to item 1 of refs
	set sheetIdx to item 2 of refs
	set tableIdx to item 3 of refs
	tell application id "com.apple.Numbers"
		set s to sheet sheetIdx of document id docId
		set t to table tableIdx of s
		if rowIdx < 1 or colIdx < 1 or rowIdx > (row count of t) or colIdx > (column count of t) then
			error ("CELL_OUT_OF_BOUNDS|Cell " & cellAddress & " is outside the table bounds (" & (row count of t) & " rows x " & (column count of t) & " columns).")
		end if
		set c to cell cellAddress of t
		set prevValue to value of c
		set prevFormula to formula of c
		set newValue to my decodeCellToken(cellToken)
		set failed to false
		try
			my applyCellValue(c, newValue, (text 1 of cellToken))
		on error
			set failed to true
		end try
		set curFormula to formula of c
		if failed or (((text 1 of cellToken) is "F") and (curFormula is missing value)) then
			my restoreCell(c, prevValue, prevFormula)
			error "FORMULA_NOT_APPLIED|Numbers rejected the formula; the cell was restored to its previous contents. Check the syntax and the Mac's regional formula separators (for example, use semicolons between function arguments when the decimal separator is a comma)."
		end if
		set curValue to value of c
		set formattedValue to formatted value of c
		set frag to "{" & (my jKey("document_id")) & (my jsonString(docId)) & ","
		set frag to frag & (my jKey("sheet")) & (my jsonString((name of s) as text)) & ","
		set frag to frag & (my jKey("table")) & (my jsonString((name of t) as text)) & ","
		set frag to frag & (my jKey("cell")) & (my jsonString(cellAddress)) & ","
		set frag to frag & (my jKey("value")) & (my jsonCellValue(curValue)) & ","
		set frag to frag & (my jKey("formatted_value")) & (my jsonTextOrNull(formattedValue)) & ","
		set frag to frag & (my jKey("formula")) & (my jsonTextOrNull(curFormula)) & ","
		set frag to frag & (my jKey("previous_value")) & (my jsonCellValue(prevValue)) & ","
		set frag to frag & (my jKey("previous_formula")) & (my jsonTextOrNull(prevFormula))
		return frag & "}"
	end tell
end run`),
    args: [docRef, sheetRef, tableRef, cell, String(row), String(column), token],
  };
}

export function writeRangeProgram(
  options: RangeProgramOptions & { columnCount: number; tokens: string[] },
): AppleScriptProgram {
  return {
    script: buildProgram(String.raw`on run argv
	set docRef to item 1 of argv
	set sheetRef to item 2 of argv
	set tableRef to item 3 of argv
	set rangeText to item 4 of argv
	set startRow to (item 5 of argv) as integer
	set startCol to (item 6 of argv) as integer
	set endRow to (item 7 of argv) as integer
	set endCol to (item 8 of argv) as integer
	set tokenCount to (count of argv) - 8
	set rowsCount to endRow - startRow + 1
	set colsCount to endCol - startCol + 1
	if tokenCount is not (rowsCount * colsCount) then error ("CELL_COUNT_MISMATCH|Expected " & (rowsCount * colsCount) & " cell tokens, received " & tokenCount & ".")
	set refs to my resolveTable(docRef, sheetRef, tableRef)
	set docId to item 1 of refs
	set sheetIdx to item 2 of refs
	set tableIdx to item 3 of refs
	tell application id "com.apple.Numbers"
		set s to sheet sheetIdx of document id docId
		set t to table tableIdx of s
		if startRow < 1 or startCol < 1 or endRow > (row count of t) or endCol > (column count of t) then
			error ("RANGE_OUT_OF_BOUNDS|Range " & rangeText & " is outside the table bounds (" & (row count of t) & " rows x " & (column count of t) & " columns).")
		end if
		set rg to range rangeText of t
		set decoded to {}
		repeat with i from 1 to tokenCount
			set end of decoded to my decodeCellToken(item (i + 8) of argv)
		end repeat
		-- Formulas are applied and verified first. If Numbers rejects one, every
		-- formula cell changed by this call is restored before any plain value is written.
		set changedIdx to {}
		set prevVals to {}
		set prevForms to {}
		repeat with i from 1 to tokenCount
			set tok to item (i + 8) of argv
			if (text 1 of tok) is "F" then
				set c to cell i of rg
				set pv to value of c
				set pf to formula of c
				set end of changedIdx to i
				set end of prevVals to pv
				set end of prevForms to pf
				set failed to false
				try
					my applyCellValue(c, item i of decoded, "F")
				on error
					set failed to true
				end try
				if failed or ((formula of c) is missing value) then
					repeat with j from (count of changedIdx) to 1 by -1
						set k to item j of changedIdx
						set cc to cell k of rg
						my restoreCell(cc, item j of prevVals, item j of prevForms)
					end repeat
					set relRow to (((i - 1) div colsCount) + 1)
					set relCol to (((i - 1) mod colsCount) + 1)
					error ("FORMULA_NOT_APPLIED|Numbers rejected a formula at row " & relRow & ", column " & relCol & " of " & rangeText & "; formula cells changed by this call were restored. Check the syntax and the Mac's regional formula separators (for example, use semicolons between function arguments when the decimal separator is a comma).")
				end if
			end if
		end repeat
		repeat with i from 1 to tokenCount
			set tok to item (i + 8) of argv
			if (text 1 of tok) is not "F" then my applyCellValue(cell i of rg, item i of decoded, (text 1 of tok))
		end repeat
		set valuesList to value of every cell of rg
		set frag to "{" & (my jKey("document_id")) & (my jsonString(docId)) & ","
		set frag to frag & (my jKey("sheet")) & (my jsonString((name of s) as text)) & ","
		set frag to frag & (my jKey("table")) & (my jsonString((name of t) as text)) & ","
		set frag to frag & (my jKey("range")) & (my jsonString(rangeText)) & ","
		set frag to frag & (my jKey("rows")) & (rowsCount as text) & ","
		set frag to frag & (my jKey("columns")) & (colsCount as text) & ","
		set frag to frag & (my jKey("written")) & (tokenCount as text) & ","
		set frag to frag & (my jKey("values")) & (my jsonFlat(valuesList))
		return frag & "}"
	end tell
end run`),
    args: [
      options.docRef,
      options.sheetRef,
      options.tableRef,
      options.range,
      String(options.startRow),
      String(options.startColumn),
      String(options.endRow),
      String(options.endColumn),
      ...options.tokens,
    ],
  };
}

export function setFormulaProgram(
  docRef: string,
  sheetRef: string,
  tableRef: string,
  cell: string,
  row: number,
  column: number,
  formula: string,
): AppleScriptProgram {
  return {
    script: buildProgram(String.raw`on run argv
	set docRef to item 1 of argv
	set sheetRef to item 2 of argv
	set tableRef to item 3 of argv
	set cellAddress to item 4 of argv
	set rowIdx to (item 5 of argv) as integer
	set colIdx to (item 6 of argv) as integer
	set formulaText to item 7 of argv
	set refs to my resolveTable(docRef, sheetRef, tableRef)
	set docId to item 1 of refs
	set sheetIdx to item 2 of refs
	set tableIdx to item 3 of refs
	tell application id "com.apple.Numbers"
		set s to sheet sheetIdx of document id docId
		set t to table tableIdx of s
		if rowIdx < 1 or colIdx < 1 or rowIdx > (row count of t) or colIdx > (column count of t) then
			error ("CELL_OUT_OF_BOUNDS|Cell " & cellAddress & " is outside the table bounds (" & (row count of t) & " rows x " & (column count of t) & " columns).")
		end if
		set c to cell cellAddress of t
		set prevValue to value of c
		set prevFormula to formula of c
		set failed to false
		try
			my applyCellValue(c, formulaText, "F")
		on error
			set failed to true
		end try
		set curFormula to formula of c
		if failed or (curFormula is missing value) then
			my restoreCell(c, prevValue, prevFormula)
			error "FORMULA_NOT_APPLIED|Numbers rejected the formula; the cell was restored to its previous contents. Check the syntax and the Mac's regional formula separators (for example, use semicolons between function arguments when the decimal separator is a comma)."
		end if
		set curValue to value of c
		set formattedValue to formatted value of c
		set frag to "{" & (my jKey("document_id")) & (my jsonString(docId)) & ","
		set frag to frag & (my jKey("sheet")) & (my jsonString((name of s) as text)) & ","
		set frag to frag & (my jKey("table")) & (my jsonString((name of t) as text)) & ","
		set frag to frag & (my jKey("cell")) & (my jsonString(cellAddress)) & ","
		set frag to frag & (my jKey("formula")) & (my jsonString(curFormula)) & ","
		set frag to frag & (my jKey("value")) & (my jsonCellValue(curValue)) & ","
		set frag to frag & (my jKey("formatted_value")) & (my jsonTextOrNull(formattedValue)) & ","
		set frag to frag & (my jKey("previous_value")) & (my jsonCellValue(prevValue)) & ","
		set frag to frag & (my jKey("previous_formula")) & (my jsonTextOrNull(prevFormula))
		return frag & "}"
	end tell
end run`),
    args: [docRef, sheetRef, tableRef, cell, String(row), String(column), formula],
  };
}
