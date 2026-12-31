import { hexColorToChannels } from "../cells.js";
import { buildProgram, type AppleScriptProgram } from "./program.js";

export interface FormatRangeOptions {
  docRef: string;
  sheetRef: string;
  tableRef: string;
  range: string;
  startRow: number;
  startColumn: number;
  endRow: number;
  endColumn: number;
  fontName?: string;
  fontSize?: number;
  format?: string;
  alignment?: string;
  verticalAlignment?: string;
  textColor?: string;
  backgroundColor?: string;
  textWrap?: boolean;
}

export function formatRangeProgram(options: FormatRangeOptions): AppleScriptProgram {
  const textColor = options.textColor ? hexColorToChannels(options.textColor) : undefined;
  const background = options.backgroundColor ? hexColorToChannels(options.backgroundColor) : undefined;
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
	set fontName to item 9 of argv
	set fontSizeText to item 10 of argv
	set formatName to item 11 of argv
	set alignName to item 12 of argv
	set valignName to item 13 of argv
	set tr to item 14 of argv
	set tg to item 15 of argv
	set tb to item 16 of argv
	set br to item 17 of argv
	set bg to item 18 of argv
	set bb to item 19 of argv
	set wrapText to item 20 of argv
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
		if fontName is not "" then set font name of rg to fontName
		if fontSizeText is not "" then set font size of rg to (my parseReal(fontSizeText))
		if formatName is not "" then
			if formatName is "automatic" then
				set format of rg to automatic
			else if formatName is "checkbox" then
				set format of rg to checkbox
			else if formatName is "currency" then
				set format of rg to currency
			else if formatName is "date and time" then
				set format of rg to date and time
			else if formatName is "fraction" then
				set format of rg to fraction
			else if formatName is "number" then
				set format of rg to number
			else if formatName is "percent" then
				set format of rg to percent
			else if formatName is "pop up menu" then
				set format of rg to pop up menu
			else if formatName is "scientific" then
				set format of rg to scientific
			else if formatName is "slider" then
				set format of rg to slider
			else if formatName is "stepper" then
				set format of rg to stepper
			else if formatName is "text" then
				set format of rg to text
			else if formatName is "duration" then
				set format of rg to duration
			else if formatName is "rating" then
				set format of rg to rating
			else if formatName is "numeral system" then
				set format of rg to numeral system
			else
				error ("UNSUPPORTED_FORMAT|Unsupported cell format: " & formatName)
			end if
		end if
		if alignName is not "" then
			if alignName is "auto align" then
				set alignment of rg to auto align
			else if alignName is "left" then
				set alignment of rg to left
			else if alignName is "center" then
				set alignment of rg to center
			else if alignName is "right" then
				set alignment of rg to right
			else if alignName is "justify" then
				set alignment of rg to justify
			else
				error ("UNSUPPORTED_ALIGNMENT|Unsupported horizontal alignment: " & alignName)
			end if
		end if
		if valignName is not "" then
			if valignName is "top" then
				set vertical alignment of rg to top
			else if valignName is "center" then
				set vertical alignment of rg to center
			else if valignName is "bottom" then
				set vertical alignment of rg to bottom
			else
				error ("UNSUPPORTED_ALIGNMENT|Unsupported vertical alignment: " & valignName)
			end if
		end if
		if tr is not "" then set text color of rg to {((tr as integer)), ((tg as integer)), ((tb as integer))}
		if br is not "" then set background color of rg to {((br as integer)), ((bg as integer)), ((bb as integer))}
		if wrapText is "true" then
			set text wrap of rg to true
		else if wrapText is "false" then
			set text wrap of rg to false
		end if
		set frag to "{" & (my jKey("document_id")) & (my jsonString(docId)) & ","
		set frag to frag & (my jKey("sheet")) & (my jsonString((name of s) as text)) & ","
		set frag to frag & (my jKey("table")) & (my jsonString((name of t) as text)) & ","
		set frag to frag & (my jKey("range")) & (my jsonString(rangeText)) & ","
		set frag to frag & (my jKey("rows")) & ((endRow - startRow + 1) as text) & ","
		set frag to frag & (my jKey("columns")) & ((endCol - startCol + 1) as text) & ","
		set frag to frag & (my jKey("applied")) & "true"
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
      options.fontName ?? "",
      options.fontSize === undefined ? "" : String(options.fontSize),
      options.format ?? "",
      options.alignment ?? "",
      options.verticalAlignment ?? "",
      textColor ? String(textColor[0]) : "",
      textColor ? String(textColor[1]) : "",
      textColor ? String(textColor[2]) : "",
      background ? String(background[0]) : "",
      background ? String(background[1]) : "",
      background ? String(background[2]) : "",
      options.textWrap === undefined ? "" : options.textWrap ? "true" : "false",
    ],
  };
}
