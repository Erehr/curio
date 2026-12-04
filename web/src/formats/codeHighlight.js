// Source text coloured by its language for the text viewer, loaded the first time a file needs it; the colours come from the theme (TextView.vue).
import hljs from 'highlight.js/lib/core'
import asciidoc from 'highlight.js/lib/languages/asciidoc'
import bash from 'highlight.js/lib/languages/bash'
import c from 'highlight.js/lib/languages/c'
import clojure from 'highlight.js/lib/languages/clojure'
import cmake from 'highlight.js/lib/languages/cmake'
import coffeescript from 'highlight.js/lib/languages/coffeescript'
import cpp from 'highlight.js/lib/languages/cpp'
import csharp from 'highlight.js/lib/languages/csharp'
import css from 'highlight.js/lib/languages/css'
import dart from 'highlight.js/lib/languages/dart'
import delphi from 'highlight.js/lib/languages/delphi'
import diff from 'highlight.js/lib/languages/diff'
import dockerfile from 'highlight.js/lib/languages/dockerfile'
import dos from 'highlight.js/lib/languages/dos'
import elixir from 'highlight.js/lib/languages/elixir'
import elm from 'highlight.js/lib/languages/elm'
import erlang from 'highlight.js/lib/languages/erlang'
import fsharp from 'highlight.js/lib/languages/fsharp'
import glsl from 'highlight.js/lib/languages/glsl'
import go from 'highlight.js/lib/languages/go'
import gradle from 'highlight.js/lib/languages/gradle'
import graphql from 'highlight.js/lib/languages/graphql'
import groovy from 'highlight.js/lib/languages/groovy'
import haskell from 'highlight.js/lib/languages/haskell'
import ini from 'highlight.js/lib/languages/ini'
import java from 'highlight.js/lib/languages/java'
import javascript from 'highlight.js/lib/languages/javascript'
import json from 'highlight.js/lib/languages/json'
import julia from 'highlight.js/lib/languages/julia'
import kotlin from 'highlight.js/lib/languages/kotlin'
import latex from 'highlight.js/lib/languages/latex'
import less from 'highlight.js/lib/languages/less'
import lua from 'highlight.js/lib/languages/lua'
import makefile from 'highlight.js/lib/languages/makefile'
import markdown from 'highlight.js/lib/languages/markdown'
import nim from 'highlight.js/lib/languages/nim'
import nix from 'highlight.js/lib/languages/nix'
import objectivec from 'highlight.js/lib/languages/objectivec'
import ocaml from 'highlight.js/lib/languages/ocaml'
import perl from 'highlight.js/lib/languages/perl'
import php from 'highlight.js/lib/languages/php'
import powershell from 'highlight.js/lib/languages/powershell'
import properties from 'highlight.js/lib/languages/properties'
import protobuf from 'highlight.js/lib/languages/protobuf'
import python from 'highlight.js/lib/languages/python'
import r from 'highlight.js/lib/languages/r'
import ruby from 'highlight.js/lib/languages/ruby'
import rust from 'highlight.js/lib/languages/rust'
import scala from 'highlight.js/lib/languages/scala'
import scss from 'highlight.js/lib/languages/scss'
import sql from 'highlight.js/lib/languages/sql'
import swift from 'highlight.js/lib/languages/swift'
import tcl from 'highlight.js/lib/languages/tcl'
import typescript from 'highlight.js/lib/languages/typescript'
import vbnet from 'highlight.js/lib/languages/vbnet'
import verilog from 'highlight.js/lib/languages/verilog'
import vhdl from 'highlight.js/lib/languages/vhdl'
import x86asm from 'highlight.js/lib/languages/x86asm'
import xml from 'highlight.js/lib/languages/xml'
import yaml from 'highlight.js/lib/languages/yaml'

// each language, by highlight.js's own name (HTML asks for `javascript` and `css` by it), and the extensions written in it
const LANGUAGES = [
  ['asciidoc', 'adoc'],
  ['bash', 'sh bash zsh fish env'],
  ['c', 'c h'],
  ['clojure', 'clj cljs'],
  ['cmake', 'cmake'],
  ['coffeescript', 'coffee'],
  ['cpp', 'cpp cc cxx hpp hh hlsl'],
  ['csharp', 'cs'],
  ['css', 'css'],
  ['dart', 'dart'],
  ['delphi', 'pas'],
  ['diff', 'diff patch'],
  ['dockerfile', 'dockerfile'],
  ['dos', 'bat cmd'],
  ['elixir', 'ex exs'],
  ['elm', 'elm'],
  ['erlang', 'erl'],
  ['fsharp', 'fs fsx'],
  ['glsl', 'glsl wgsl'],
  ['go', 'go'],
  ['gradle', 'gradle'],
  ['graphql', 'graphql gql'],
  ['groovy', 'groovy'],
  ['haskell', 'hs'],
  ['ini', 'ini cfg conf toml'],
  ['java', 'java'],
  ['javascript', 'js mjs cjs jsx'],
  ['json', 'json jsonc json5 jsonl ndjson geojson webmanifest ipynb'],
  ['julia', 'jl'],
  ['kotlin', 'kt kts'],
  ['latex', 'tex bib'],
  ['less', 'less'],
  ['lua', 'lua'],
  ['makefile', 'makefile'],
  ['markdown', 'md markdown'],
  ['nim', 'nim'],
  ['nix', 'nix'],
  ['objectivec', 'm mm'],
  ['ocaml', 'ml'],
  ['perl', 'pl pm'],
  ['php', 'php'],
  ['powershell', 'ps1 psm1'],
  ['properties', 'properties'],
  ['protobuf', 'proto'],
  ['python', 'py pyw'],
  ['r', 'r'],
  ['ruby', 'rb'],
  ['rust', 'rs'],
  ['scala', 'scala'],
  ['scss', 'scss sass'],
  ['sql', 'sql'],
  ['swift', 'swift'],
  ['tcl', 'tcl'],
  ['typescript', 'ts mts cts tsx'],
  ['vbnet', 'vb'],
  ['verilog', 'v sv'],
  ['vhdl', 'vhd vhdl'],
  ['x86asm', 'asm'],
  ['xml', 'html htm xhtml mhtml mht xml xsl xslt xaml csproj sln svg vue svelte astro'],
  ['yaml', 'yaml yml'],
]
const MODULES = { asciidoc, bash, c, clojure, cmake, coffeescript, cpp, csharp, css, dart, delphi, diff, dockerfile, dos, elixir, elm, erlang, fsharp, glsl, go, gradle, graphql, groovy, haskell, ini, java, javascript, json, julia, kotlin, latex, less, lua, makefile, markdown, nim, nix, objectivec, ocaml, perl, php, powershell, properties, protobuf, python, r, ruby, rust, scala, scss, sql, swift, tcl, typescript, vbnet, verilog, vhdl, x86asm, xml, yaml }
const BY_EXT = new Map()
for (const [name, exts] of LANGUAGES) {
  hljs.registerLanguage(name, MODULES[name])
  for (const e of exts.split(' ')) BY_EXT.set(e, name)
}

/** The text as HTML, one string per line, each line closing the spans it opened and the next opening them again; null when its language isn't known. */
export function highlightLines(text, ext) {
  const lang = BY_EXT.get(ext)
  if (!lang) return null
  const html = hljs.highlight(text.replace(/\r\n?/g, '\n'), { language: lang, ignoreIllegals: true }).value
  const lines = []
  const open = []
  let line = ''
  for (const m of html.matchAll(/(<span[^>]*>)|(<\/span>)|(\n)|([^<\n]+)/g)) {
    if (m[1]) {
      open.push(m[1])
      line += m[1]
    } else if (m[2]) {
      open.pop()
      line += m[2]
    } else if (m[3]) {
      lines.push(line + '</span>'.repeat(open.length))
      line = open.join('')
    } else line += m[4]
  }
  lines.push(line + '</span>'.repeat(open.length))
  return lines
}
