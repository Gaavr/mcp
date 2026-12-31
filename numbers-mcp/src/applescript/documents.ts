import { buildProgram, type AppleScriptProgram } from "./program.js";

export function listDocumentsProgram(): AppleScriptProgram {
  return {
    script: buildProgram(String.raw`on run argv
	tell application id "com.apple.Numbers"
		set docFrags to {}
		repeat with i from 1 to count of documents
			set end of docFrags to my docSummaryJSON(document i, i)
		end repeat
		return "{" & (my jKey("documents")) & "[" & (my joinText(docFrags, ",")) & "]}"
	end tell
end run`),
    args: [],
  };
}

export function createDocumentProgram(templateName: string, targetPath: string): AppleScriptProgram {
  return {
    script: buildProgram(String.raw`on run argv
	set templateName to item 1 of argv
	set targetPath to item 2 of argv
	tell application id "com.apple.Numbers"
		if templateName is "" then
			set d to make new document
		else
			set chosenTemplate to missing value
			set templateNames to {}
			repeat with t in templates
				set tName to (name of t) as text
				set end of templateNames to tName
				if tName is templateName then
					set chosenTemplate to contents of t
					exit repeat
				end if
			end repeat
			if chosenTemplate is missing value then
				error ("TEMPLATE_NOT_FOUND|Template " & quote & templateName & quote & " not found. Available templates: " & (my joinText(templateNames, ", ")))
			end if
			set d to make new document with properties {document template:chosenTemplate}
		end if
		set docId to (id of d) as text
		set savedJson to "null"
		if targetPath is not "" then
			save d in (POSIX file targetPath)
			set savedJson to my jsonString(targetPath)
		end if
		return "{" & (my jKey("saved_to")) & savedJson & "," & (my jKey("document")) & (my docSummaryJSON(document id docId, my documentIndexByID(docId))) & "}"
	end tell
end run`),
    args: [templateName, targetPath],
  };
}

export function openDocumentProgram(targetPath: string): AppleScriptProgram {
  return {
    script: buildProgram(String.raw`on run argv
	set targetPath to item 1 of argv
	tell application id "com.apple.Numbers"
		repeat with d in every document
			set p to file of d
			if p is not missing value then
				if (POSIX path of p) is targetPath then
					set did to (id of d) as text
					return "{" & (my jKey("already_open")) & "true," & (my jKey("document")) & (my docSummaryJSON(document id did, my documentIndexByID(did))) & "}"
				end if
			end if
		end repeat
		open (POSIX file targetPath)
		repeat with d in every document
			set p to file of d
			if p is not missing value then
				if (POSIX path of p) is targetPath then
					set did to (id of d) as text
					return "{" & (my jKey("already_open")) & "false," & (my jKey("document")) & (my docSummaryJSON(document id did, my documentIndexByID(did))) & "}"
				end if
			end if
		end repeat
		error ("OPEN_FAILED|Numbers did not open a document at " & targetPath)
	end tell
end run`),
    args: [targetPath],
  };
}

export function saveDocumentProgram(docRef: string, targetPath: string): AppleScriptProgram {
  return {
    script: buildProgram(String.raw`on run argv
	set docRef to item 1 of argv
	set targetPath to item 2 of argv
	set docId to my resolveDocRef(docRef)
	tell application id "com.apple.Numbers"
		set d to document id docId
		set p to file of d
		set existingPath to ""
		if p is not missing value then set existingPath to POSIX path of p
		if targetPath is "" then
			if existingPath is "" then error "NO_PATH|This document has no file path yet. Pass a target path ending in .numbers to save it for the first time."
			save d
			set modeName to "saved"
		else if existingPath is not "" and existingPath is targetPath then
			save d
			set modeName to "saved"
		else
			save d in (POSIX file targetPath)
			if existingPath is "" then
				set modeName to "saved_first_time"
			else
				set modeName to "copy_saved"
			end if
		end if
		return "{" & (my jKey("mode")) & (my jsonString(modeName)) & "," & (my jKey("target_path")) & (my jsonString(targetPath)) & "," & (my jKey("document")) & (my docSummaryJSON(document id docId, my documentIndexByID(docId))) & "}"
	end tell
end run`),
    args: [docRef, targetPath],
  };
}

export function closeDocumentProgram(docRef: string, save: boolean): AppleScriptProgram {
  return {
    script: buildProgram(String.raw`on run argv
	set docRef to item 1 of argv
	set saveFlag to item 2 of argv
	set docId to my resolveDocRef(docRef)
	tell application id "com.apple.Numbers"
		set d to document id docId
		set wasModified to modified of d
		set docP to file of d
		set hasPath to (docP is not missing value)
		set summaryJson to my docSummaryJSON(d, my documentIndexByID(docId))
		if saveFlag is "true" then
			if wasModified and (not hasPath) then
				error "UNSAVED_DOCUMENT|The document has no file path yet, so it cannot be saved while closing. Save it first with numbers_save_document, or close without saving."
			end if
			close d saving yes
			if wasModified then
				set modeName to "saved_and_closed"
			else
				set modeName to "closed_clean"
			end if
		else
			close d saving no
			if wasModified then
				set modeName to "discarded_changes"
			else
				set modeName to "closed_clean"
			end if
		end if
		return "{" & (my jKey("mode")) & (my jsonString(modeName)) & "," & (my jKey("document")) & summaryJson & "}"
	end tell
end run`),
    args: [docRef, save ? "true" : "false"],
  };
}

export function setActiveSheetProgram(docRef: string, sheetName: string): AppleScriptProgram {
  return {
    script: buildProgram(String.raw`on run argv
	set docRef to item 1 of argv
	set sheetName to item 2 of argv
	set docId to my resolveDocRef(docRef)
	set sheetIdx to my resolveSheetIndex(docId, sheetName)
	tell application id "com.apple.Numbers"
		set d to document id docId
		set active sheet of d to sheet sheetIdx of d
		return "{" & (my jKey("document_id")) & (my jsonString(docId)) & "," & (my jKey("active_sheet")) & (my jsonString((name of active sheet of d) as text)) & "}"
	end tell
end run`),
    args: [docRef, sheetName],
  };
}

export function getDocumentStructureProgram(docRef: string): AppleScriptProgram {
  return {
    script: buildProgram(String.raw`on run argv
	set docRef to item 1 of argv
	set docId to my resolveDocRef(docRef)
	tell application id "com.apple.Numbers"
		set d to document id docId
		set activeName to (name of active sheet of d) as text
		set sheetParts to {}
		repeat with si from 1 to count of sheets of d
			set s to sheet si of d
			set sName to (name of s) as text
			set tableParts to {}
			repeat with ti from 1 to count of tables of s
				set end of tableParts to my tableMetaJSON(table ti of s, ti)
			end repeat
			set sheetFrag to "{" & (my jKey("index")) & ((si as integer) as text) & ","
			set sheetFrag to sheetFrag & (my jKey("name")) & (my jsonString(sName)) & ","
			set sheetFrag to sheetFrag & (my jKey("active")) & (my jsonBool(sName is activeName)) & ","
			set sheetFrag to sheetFrag & (my jKey("tables")) & "[" & (my joinText(tableParts, ",")) & "]}"
			set end of sheetParts to sheetFrag
		end repeat
		set metaJson to my docSummaryJSON(d, my documentIndexByID(docId))
		set metaWithoutBrace to text 1 thru -2 of metaJson
		return metaWithoutBrace & "," & (my jKey("sheets")) & "[" & (my joinText(sheetParts, ",")) & "]}"
	end tell
end run`),
    args: [docRef],
  };
}
