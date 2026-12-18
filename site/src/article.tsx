import { type CSSProperties, useEffect, useRef, useState } from 'react'
import { Link } from '@tanstack/react-router'
import { type LucideIcon, Check, CircleCheck, Copy, Download, LockKeyhole, Monitor, Terminal } from 'lucide-react'
import type { BehaviorTable, Guide } from './guides'
import { clientSource, type Example } from './examples'

const statusIcons: Partial<Record<string, LucideIcon>> = {
  Synced: CircleCheck,
  'Synced, encrypted': LockKeyhole,
  'Machine-specific': Monitor,
}

// Inline code, emphasis and internal guide links are the only supported markup.
function Paragraph({ text }: { text: string }) {
  const parts = text.split(/(`[^`]+`|\*\*[^*]+\*\*|\[[^\]]+\]\(\/[-a-z]*\))/)
  return (
    <p>{parts.map((part, i) => {
      if (i % 2 === 0) return part
      if (part.startsWith('`')) return <code key={i}>{part.slice(1, -1)}</code>
      if (part.startsWith('**')) return <strong key={i}>{part.slice(2, -2)}</strong>
      const [label, path] = part.slice(1, -1).split('](')
      return <Link key={i} to={path}>{label}</Link>
    })}</p>
  )
}

function Behaviors({ table }: { table: BehaviorTable }) {
  return (
    <div className={table.statusIcons ? 'table-frame' : 'table-frame comparison'}>
      <table>
        <caption className="sr-only">{table.caption}</caption>
        <thead>
          <tr>{table.columns.map(column => <th scope="col" key={column}>{column}</th>)}</tr>
        </thead>
        <tbody>
          {table.rows.map(([item, behavior]) => {
            const Icon = table.statusIcons && statusIcons[behavior]
            return (
              <tr key={item}>
                <th scope="row">{item}</th>
                <td>
                  {Icon ? <span className={behavior === 'Machine-specific' ? 'status local' : 'status'}>
                    <Icon aria-hidden="true" size={16} />{behavior}
                  </span> : behavior}
                </td>
              </tr>
            )
          })}
        </tbody>
      </table>
    </div>
  )
}

function Snippet({ example }: { example: Example }) {
  const [label, setLabel] = useState('Copy')
  const timeout = useRef<number | undefined>(undefined)
  useEffect(() => () => clearTimeout(timeout.current), [])

  async function copy() {
    try {
      await navigator.clipboard.writeText(example.code)
      setLabel('Copied')
    } catch {
      setLabel('Select text to copy')
    }
    clearTimeout(timeout.current)
    timeout.current = window.setTimeout(() => setLabel('Copy'), 2300)
  }

  return (
    <div className="snippet">
      <div>
        <span><Terminal aria-hidden="true" size={15} />{example.language} · {example.testAgent ? 'Test agent' : 'Local prototype'}</span>
        <button onClick={copy} aria-live="polite">
          {label === 'Copied' ? <Check size={15} aria-hidden="true" /> : <Copy size={15} aria-hidden="true" />}
          {label}
        </button>
      </div>
      <pre><code>{example.code.split('\n').map((line, i, lines) => (
        <span className="line" key={i} style={{ '--indent': (line.length - line.trimStart().length + 2) + 'ch' } as CSSProperties}>
          {line}{i < lines.length - 1 && '\n'}
        </span>
      ))}</code></pre>
    </div>
  )
}

export function Article({ guide }: { guide: Guide }) {
  return (
    <article aria-labelledby="title">
      {guide.path === '/what-syncs' && <img className="paired" src="/paired.svg" alt="" width="156" height="56" />}
      <div className="article-label">
        <span>{guide.group}</span>
        <span className="preview">{guide.prototype ? 'Simulated' : 'Design preview'}</span>
      </div>
      <h1 id="title">{guide.title}</h1>
      <p className="lead">{guide.lead}</p>
      {guide.path === '/build-a-client' && (
        <a className="download" download="watch.py" href={`data:text/plain;charset=utf-8,${encodeURIComponent(clientSource)}`}>
          <Download size={16} aria-hidden="true" /> Download watch.py
        </a>
      )}
      {guide.path === '/' && <img className="meadow" src="/meadow.svg" alt="" width="320" height="72" />}
      {guide.sections.map(section => (
        <section key={section.id} id={section.id} tabIndex={-1} aria-label={section.title}>
          {section.id !== 'overview' && <h2>{section.title}</h2>}
          {section.blocks.map((block, index) => {
            if (typeof block === 'string') {
              return <Paragraph key={index} text={block} />
            }
            return 'rows' in block
              ? <Behaviors key={index} table={block} />
              : <Snippet key={index} example={block} />
          })}
        </section>
      ))}
    </article>
  )
}
