package main

import (
	"encoding/json"
	"flag"
	"fmt"
	"os"

	"regle"
	"regle/internal/puzzle"
)

func runBuild(args []string) int {
	fs := flag.NewFlagSet("build", flag.ContinueOnError)
	templateFlag := fs.String("template", "", "path to template.html (default: embedded template.html)")
	outFlag := fs.String("out", "", "output HTML file path (writes to stdout if omitted)")
	fs.Usage = func() {
		fmt.Fprintf(os.Stderr, "usage: regle build [flags] <puzzle.json>\n")
		fs.PrintDefaults()
	}

	if err := fs.Parse(args); err != nil {
		if err == flag.ErrHelp {
			return 0
		}
		return 2
	}

	if fs.NArg() != 1 {
		fs.Usage()
		return 2
	}

	inPath := expandHome(fs.Arg(0))
	jsonBytes, err := os.ReadFile(inPath)
	if err != nil {
		fmt.Fprintf(os.Stderr, "error: read %s: %v\n", inPath, err)
		return 1
	}

	var raw puzzle.RawPuzzle
	if err := json.Unmarshal(jsonBytes, &raw); err != nil {
		fmt.Fprintf(os.Stderr, "error: parse %s: %v\n", inPath, err)
		return 1
	}

	p, err := puzzle.Prepare(raw)
	if err != nil {
		fmt.Fprintf(os.Stderr, "error: invalid puzzle: %v\n", err)
		return 1
	}

	tplStr := regle.DefaultTemplate
	if *templateFlag != "" {
		tplPath := expandHome(*templateFlag)
		b, err := os.ReadFile(tplPath)
		if err != nil {
			fmt.Fprintf(os.Stderr, "error: read template %s: %v\n", tplPath, err)
			return 1
		}
		tplStr = string(b)
	}

	rendered, err := puzzle.RenderHTML(tplStr, p)
	if err != nil {
		fmt.Fprintf(os.Stderr, "error: render html: %v\n", err)
		return 1
	}

	if *outFlag != "" {
		outPath := expandHome(*outFlag)
		if err := puzzle.WriteFileAtomic(outPath, []byte(rendered), 0o644); err != nil {
			fmt.Fprintf(os.Stderr, "error: write %s: %v\n", outPath, err)
			return 1
		}
	} else {
		_, _ = os.Stdout.WriteString(rendered)
	}
	return 0
}
