/**
 * Shared AppleScript handlers prepended to every static program.
 *
 * Nothing in this file is dynamic user input: user values arrive only through
 * `argv` (see buildProgram) and are matched against names or parsed by the
 * handlers below. No `run script` / `do shell script` is used anywhere.
 */
export const APPLESCRIPT_PRELUDE = String.raw`use AppleScript version "2.4"
use scripting additions

on replaceText(txt, findStr, replStr)
	set oldTID to AppleScript's text item delimiters
	try
		set AppleScript's text item delimiters to findStr
		set parts to text items of txt
		set AppleScript's text item delimiters to replStr
		set txt to parts as text
		set AppleScript's text item delimiters to oldTID
	on error msg number errNum
		set AppleScript's text item delimiters to oldTID
		error msg number errNum
	end try
	return txt
end replaceText

on joinText(parts, delim)
	if (count of parts) = 0 then return ""
	set oldTID to AppleScript's text item delimiters
	try
		set AppleScript's text item delimiters to delim
		set outText to parts as text
		set AppleScript's text item delimiters to oldTID
	on error msg number errNum
		set AppleScript's text item delimiters to oldTID
		error msg number errNum
	end try
	return outText
end joinText

on pad2(n)
	set s to (n as integer) as text
	if (length of s) < 2 then return "0" & s
	return s
end pad2

on hexPair(n)
	set digits to "0123456789abcdef"
	set hi to ((n div 16) mod 16) + 1
	set lo to (n mod 16) + 1
	return (character hi of digits) & (character lo of digits)
end hexPair

on jKey(k)
	return quote & k & quote & ":"
end jKey

on jsonBool(flag)
	if flag then return "true"
	return "false"
end jsonBool

on jsonString(valueText)
	set bs to ASCII character 92
	set q to quote
	set t to valueText as text
	set t to my replaceText(t, bs, bs & bs)
	set t to my replaceText(t, q, bs & q)
	set t to my replaceText(t, linefeed, bs & "n")
	set t to my replaceText(t, return, bs & "r")
	set t to my replaceText(t, tab, bs & "t")
	set needsClean to false
	repeat with i from 1 to count of t
		set cid to id of (character i of t)
		-- For decomposed Unicode (e.g. Cyrillic "й" stored as и + combining breve),
		-- id of character returns a list of code points. Such clusters are not
		-- control characters; comparing the list with 32 would raise an error.
		if (class of cid) is not list then
			if cid < 32 then
				set needsClean to true
				exit repeat
			end if
		end if
	end repeat
	if needsClean then
		set pieces to {}
		repeat with i from 1 to count of t
			set ch to character i of t
			set cid to id of ch
			if (class of cid) is list then
				set end of pieces to ch
			else if cid < 32 then
				set end of pieces to bs & "u00" & my hexPair(cid)
			else
				set end of pieces to ch
			end if
		end repeat
		set t to my joinText(pieces, "")
	end if
	return q & t & q
end jsonString

on jsonTextOrNull(valueText)
	if valueText is missing value then return "null"
	return my jsonString(valueText)
end jsonTextOrNull

on decimalSeparator()
	return text 2 of (1.5 as text)
end decimalSeparator

on jsonNumber(n)
	set t to n as text
	set dec to my decimalSeparator()
	if dec is not "." then set t to my replaceText(t, dec, ".")
	return t
end jsonNumber

on parseReal(txt)
	set t to txt as text
	set dec to my decimalSeparator()
	if dec is not "." then set t to my replaceText(t, ".", dec)
	return t as real
end parseReal

on isoDate(d)
	set y to (year of d) as integer
	set mo to (month of d) as integer
	set dy to (day of d) as integer
	set hh to (hours of d) as integer
	set mi to (minutes of d) as integer
	set ss to (seconds of d) as integer
	return (y as text) & "-" & my pad2(mo) & "-" & my pad2(dy) & "T" & my pad2(hh) & ":" & my pad2(mi) & ":" & my pad2(ss)
end isoDate

on jsonCellValue(v)
	if v is missing value then return "null"
	set c to class of v
	if c is text or c is Unicode text then return my jsonString(v)
	if c is boolean then return my jsonBool(v)
	if c is integer or c is real then return my jsonNumber(v)
	if c is date then return my jsonString(my isoDate(v))
	return my jsonString(v as text)
end jsonCellValue

on jsonFlat(valuesList)
	if (class of valuesList) is not list then return "[" & (my jsonCellValue(valuesList)) & "]"
	set parts to {}
	repeat with i from 1 to count of valuesList
		set end of parts to my jsonCellValue(item i of valuesList)
	end repeat
	return "[" & (my joinText(parts, ",")) & "]"
end jsonFlat

on jsonNullableTextFlat(valuesList)
	if (class of valuesList) is not list then return "[" & (my jsonTextOrNull(valuesList)) & "]"
	set parts to {}
	repeat with i from 1 to count of valuesList
		set end of parts to my jsonTextOrNull(item i of valuesList)
	end repeat
	return "[" & (my joinText(parts, ",")) & "]"
end jsonNullableTextFlat

on decodeCellToken(tok)
	if (length of tok) < 1 then error "INVALID_CELL_TOKEN|Empty cell token."
	set tokenKind to text 1 of tok
	if (length of tok) > 1 then
		set payload to text 2 thru -1 of tok
	else
		set payload to ""
	end if
	if tokenKind is "M" then return missing value
	if tokenKind is "B" then return (payload is "true")
	if tokenKind is "N" then return my parseReal(payload)
	if tokenKind is "T" then return payload
	if tokenKind is "F" then return payload
	error "INVALID_CELL_TOKEN|Unknown cell token kind."
end decodeCellToken

on applyCellValue(c, newValue, tokenKind)
	tell application id "com.apple.Numbers"
		if tokenKind is "T" then
			-- On a cell whose format is already text, a leading apostrophe would be
			-- stored literally. Everywhere else the apostrophe forces literal text
			-- (so "=1+1" and "-1" are not turned into a formula or number).
			set fmtName to (format of c) as text
			if fmtName is "text" then
				set value of c to newValue
			else
				set value of c to ("'" & newValue)
			end if
			return
		end if
		if tokenKind is "M" then
			set value of c to newValue
			return
		end if
		set fmtName to (format of c) as text
		if tokenKind is "N" or tokenKind is "F" then
			-- Numbers keeps text-format cells as text even when a number or formula
			-- is assigned. Switch those cells back to Automatic first.
			if fmtName is "text" then set format of c to automatic
			set value of c to newValue
			return
		end if
		if tokenKind is "B" then
			if fmtName is "text" then
				set format of c to automatic
				set fmtName to "automatic"
			end if
			if fmtName is not "automatic" then
				set value of c to newValue
				return
			end if
			-- An untyped automatic cell coerces a directly assigned boolean to 1/0.
			-- Going through the checkbox format once makes Numbers store a real boolean.
			set format of c to checkbox
			try
				set value of c to newValue
				set format of c to automatic
			on error msg number errNum
				set format of c to automatic
				error msg number errNum
			end try
			return
		end if
		set value of c to newValue
	end tell
end applyCellValue

on restoreCell(c, prevValue, prevFormula)
	tell application id "com.apple.Numbers"
		if prevFormula is not missing value then
			set value of c to prevFormula
		else if prevValue is missing value then
			set value of c to missing value
		else
			set cls to class of prevValue
			if cls is text or cls is Unicode text then
				set fmtName to (format of c) as text
				if fmtName is "text" then
					set value of c to prevValue
				else
					set value of c to ("'" & prevValue)
				end if
			else
				set value of c to prevValue
			end if
		end if
	end tell
end restoreCell

on resolveDocRef(docRef)
	tell application id "com.apple.Numbers"
		if docRef is "" then
			if (count of documents) = 0 then error "NO_DOCUMENT|No open Numbers documents. Create or open a document first."
			return (id of document 1) as text
		end if
		repeat with d in every document
			if ((id of d) as text) is docRef then return docRef
		end repeat
		set matches to {}
		repeat with d in every document
			if ((name of d) as text) is docRef then set end of matches to ((id of d) as text)
		end repeat
		if (count of matches) = 1 then return item 1 of matches
		if (count of matches) > 1 then error ("AMBIGUOUS_DOCUMENT|Multiple open documents are named " & quote & docRef & quote & ". Pass document_id from numbers_list_documents.")
		set namesList to {}
		repeat with d in every document
			set end of namesList to ((name of d) as text)
		end repeat
		error ("DOCUMENT_NOT_FOUND|No open document matches " & quote & docRef & quote & ". Open documents: " & (my joinText(namesList, ", ")))
	end tell
end resolveDocRef

on resolveSheetIndex(docId, sheetRef)
	tell application id "com.apple.Numbers"
		set d to document id docId
		set namesList to {}
		if sheetRef is "" then
			set targetName to (name of active sheet of d) as text
			repeat with i from 1 to count of sheets of d
				set n to (name of sheet i of d) as text
				if n is targetName then return i
			end repeat
		end if
		repeat with i from 1 to count of sheets of d
			set n to (name of sheet i of d) as text
			set end of namesList to n
			if n is sheetRef then return i
		end repeat
		error ("SHEET_NOT_FOUND|Sheet " & quote & sheetRef & quote & " not found. Sheets: " & (my joinText(namesList, ", ")))
	end tell
end resolveSheetIndex

on resolveTableIndex(docId, sheetIdx, tableRef)
	tell application id "com.apple.Numbers"
		set s to sheet sheetIdx of document id docId
		set sName to (name of s) as text
		set tCount to count of tables of s
		if tCount = 0 then error ("NO_TABLE|Sheet " & quote & sName & quote & " has no tables.")
		if tableRef is "" then return 1
		set matches to {}
		set namesList to {}
		repeat with i from 1 to tCount
			set n to (name of table i of s) as text
			set end of namesList to n
			if n is tableRef then set end of matches to i
		end repeat
		if (count of matches) = 1 then return item 1 of matches
		if (count of matches) > 1 then error ("AMBIGUOUS_TABLE|Multiple tables on sheet " & quote & sName & quote & " are named " & quote & tableRef & quote & ".")
		error ("TABLE_NOT_FOUND|Table " & quote & tableRef & quote & " not found on sheet " & quote & sName & quote & ". Tables: " & (my joinText(namesList, ", ")))
	end tell
end resolveTableIndex

on resolveTable(docRef, sheetRef, tableRef)
	set docId to my resolveDocRef(docRef)
	set sheetIdx to my resolveSheetIndex(docId, sheetRef)
	set tableIdx to my resolveTableIndex(docId, sheetIdx, tableRef)
	return {docId, sheetIdx, tableIdx}
end resolveTable

on documentIndexByID(docId)
	tell application id "com.apple.Numbers"
		repeat with i from 1 to count of documents
			if ((id of document i) as text) is docId then return i
		end repeat
	end tell
	return 0
end documentIndexByID

on docSummaryJSON(d, idx)
	tell application id "com.apple.Numbers"
		set docPathJSON to "null"
		set p to file of d
		if p is not missing value then set docPathJSON to my jsonString(POSIX path of p)
		set frag to "{" & (my jKey("index")) & ((idx as integer) as text) & ","
		set frag to frag & (my jKey("id")) & (my jsonString((id of d) as text)) & ","
		set frag to frag & (my jKey("name")) & (my jsonString((name of d) as text)) & ","
		set frag to frag & (my jKey("path")) & docPathJSON & ","
		set frag to frag & (my jKey("modified")) & (my jsonBool(modified of d)) & ","
		set frag to frag & (my jKey("active_sheet")) & (my jsonString((name of active sheet of d) as text)) & ","
		set frag to frag & (my jKey("sheet_count")) & ((count of sheets of d) as text)
		return frag & "}"
	end tell
end docSummaryJSON

on tableMetaJSON(t, idx)
	tell application id "com.apple.Numbers"
		set frag to "{" & (my jKey("index")) & ((idx as integer) as text) & ","
		set frag to frag & (my jKey("name")) & (my jsonString((name of t) as text)) & ","
		set frag to frag & (my jKey("row_count")) & ((row count of t) as text) & ","
		set frag to frag & (my jKey("column_count")) & ((column count of t) as text) & ","
		set frag to frag & (my jKey("header_row_count")) & ((header row count of t) as text) & ","
		set frag to frag & (my jKey("header_column_count")) & ((header column count of t) as text) & ","
		set frag to frag & (my jKey("footer_row_count")) & ((footer row count of t) as text) & ","
		set frag to frag & (my jKey("range")) & (my jsonString(((name of cell range of t) as text)))
		return frag & "}"
	end tell
end tableMetaJSON
`;
