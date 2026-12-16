package regle

import _ "embed"

// DefaultTemplate is the embedded minimal daily puzzle HTML template.
//
//go:embed template.html
var DefaultTemplate string

// DefaultFreqList is the embedded Google 20k English frequency wordlist.
//
//go:embed data/google-20k.txt
var DefaultFreqList string
