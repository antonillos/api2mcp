def budget:
  .max_warnings.rust as $limit
  | if .threshold == 8 and ($limit | type == "number" and . >= 0 and . == floor)
    then $limit else error("Invalid CRAP baseline") end;

(.[0] | budget) as $previous
| (.[1] | budget) as $limit
| if $limit > $previous then error("CRAP warning budget cannot increase") else . end
| .[2].entries
| if type != "array" or length == 0 then error("Empty CRAP report") else . end
| if any(.[]; (.crap | type) != "number") then error("Missing coverage in CRAP report") else . end
| map(select(.crap > 8)) | sort_by(-.crap)
| {warnings: length, limit: $limit, top: .[:5]}
| if .warnings > $limit then error("CRAP warning budget exceeded: \(.)") else . end
