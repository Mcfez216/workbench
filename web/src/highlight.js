// Syntax colours: one HighlightStyle for the editor (theme variables, so a
// theme switch recolours it without rebuilding anything). Code outside the
// editor (guides, mail) is coloured by page/src/syntax.rs.

import { HighlightStyle } from '@codemirror/language';
import { tags as t } from '@lezer/highlight';

const groups = [
  ['keyword', [t.keyword, t.controlKeyword, t.operatorKeyword, t.definitionKeyword, t.moduleKeyword, t.modifier, t.self]],
  ['type', [t.typeName, t.standard(t.typeName), t.className, t.namespace]],
  ['string', [t.string, t.special(t.string), t.character, t.regexp]],
  ['number', [t.number, t.integer, t.float, t.bool, t.null, t.atom]],
  ['comment', [t.comment, t.lineComment, t.blockComment, t.docComment]],
  ['meta', [t.processingInstruction, t.macroName, t.meta, t.annotation]],
  ['function', [t.function(t.variableName), t.function(t.propertyName), t.function(t.definition(t.variableName))]],
  ['variable', [t.variableName, t.propertyName, t.attributeName, t.definition(t.variableName)]],
  ['operator', [t.operator, t.derefOperator, t.arithmeticOperator, t.logicOperator, t.bitwiseOperator, t.compareOperator, t.updateOperator, t.definitionOperator]],
  ['punct', [t.punctuation, t.bracket, t.separator, t.paren, t.brace, t.squareBracket, t.angleBracket]],
  ['constant', [t.constant(t.variableName), t.escape, t.labelName]],
];
const cssVar = { keyword: 'syn-keyword', type: 'syn-type', string: 'syn-string', number: 'syn-number', comment: 'syn-comment', meta: 'syn-preproc',
  function: 'syn-function', variable: 'syn-variable', operator: 'syn-operator', punct: 'syn-punct', constant: 'syn-constant' };

export const editorHighlight = HighlightStyle.define([
  ...groups.map(([name, tags]) => ({ tag: tags, color: `var(--${cssVar[name]})` })),
  { tag: [t.heading, t.heading1, t.heading2, t.heading3, t.heading4], color: 'var(--syn-heading)' },
  { tag: [t.link, t.url], color: 'var(--syn-link)', textDecoration: 'underline' },
  { tag: t.strong, color: 'var(--accent)', fontWeight: 'bold' },
  { tag: t.emphasis, fontStyle: 'italic' },
  { tag: t.monospace, color: 'var(--inline-code)' },
  { tag: t.inserted, color: 'var(--diff-add-fg)' },
  { tag: t.deleted, color: 'var(--diff-del-fg)' },
  { tag: [t.changed, t.heading], color: 'var(--diff-meta)' },
  { tag: t.invalid, color: 'var(--error)' },
]);
