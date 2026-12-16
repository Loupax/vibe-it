package main

import (
	"fmt"
	"os"
)

func usage() {
	fmt.Fprintf(os.Stderr, `usage: regle <command> [flags]

commands:
  generate   generate a daily near-anagram puzzle JSON
  build      compile a puzzle JSON into a standalone HTML file
  serve      start the local web server to browse, playtest, and edit stored puzzles

run 'regle <command> -h' for command-specific flags.
`)
}

func main() {
	if len(os.Args) < 2 {
		usage()
		os.Exit(2)
	}

	switch os.Args[1] {
	case "generate", "gen":
		os.Exit(runGenerate(os.Args[2:]))
	case "build":
		os.Exit(runBuild(os.Args[2:]))
	case "serve":
		os.Exit(runServe(os.Args[2:]))
	case "-h", "--help", "help":
		usage()
		os.Exit(0)
	default:
		fmt.Fprintf(os.Stderr, "error: unknown command %q\n\n", os.Args[1])
		usage()
		os.Exit(2)
	}
}
