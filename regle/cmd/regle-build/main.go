package main

import (
	"encoding/json"
	"flag"
	"fmt"
	"os"

	"regle"
	"regle/internal/puzzle"
)

func main() {
	templateFlag := flag.String("template", "", "path to template.html (default: embedded template.html)")
	outFlag := flag.String("out", "", "output HTML file path (writes to stdout if omitted)")
	flag.Usage = func() {
		fmt.Fprintf(os.Stderr, "usage: regle-build [flags] <puzzle.json>\n")
		flag.PrintDefaults()
	}
	flag.Parse()

	if flag.NArg() != 1 {
		flag.Usage()
		os.Exit(2)
	}

	jsonBytes, err := os.ReadFile(flag.Arg(0))
	if err != nil {
		fmt.Fprintf(os.Stderr, "error: read %s: %v\n", flag.Arg(0), err)
		os.Exit(1)
	}

	var raw puzzle.RawPuzzle
	if err := json.Unmarshal(jsonBytes, &raw); err != nil {
		fmt.Fprintf(os.Stderr, "error: parse %s: %v\n", flag.Arg(0), err)
		os.Exit(1)
	}

	p, err := puzzle.Prepare(raw)
	if err != nil {
		fmt.Fprintf(os.Stderr, "error: invalid puzzle: %v\n", err)
		os.Exit(1)
	}

	tplStr := regle.DefaultTemplate
	if *templateFlag != "" {
		b, err := os.ReadFile(*templateFlag)
		if err != nil {
			fmt.Fprintf(os.Stderr, "error: read template %s: %v\n", *templateFlag, err)
			os.Exit(1)
		}
		tplStr = string(b)
	}

	rendered, err := puzzle.RenderHTML(tplStr, p)
	if err != nil {
		fmt.Fprintf(os.Stderr, "error: render html: %v\n", err)
		os.Exit(1)
	}

	if *outFlag != "" {
		if err := puzzle.WriteFileAtomic(*outFlag, []byte(rendered), 0o644); err != nil {
			fmt.Fprintf(os.Stderr, "error: write %s: %v\n", *outFlag, err)
			os.Exit(1)
		}
	} else {
		_, _ = os.Stdout.WriteString(rendered)
	}
}
