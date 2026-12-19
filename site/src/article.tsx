import { type CSSProperties, useEffect, useRef, useState } from 'react'
import { Link } from '@tanstack/react-router'
import { type LucideIcon, Check, CircleCheck, Copy, ChevronRight, Download, Link2, LockKeyhole, Monitor, Search, Terminal, X } from 'lucide-react'
import type { BehaviorTable, Guide } from './guides'
import { methodId, type Method } from './reference'
import { shell, type Example, type PythonFile } from './examples'
import { imageName, imagePath, type MacRelease } from './releases'

const statusIcons: Partial<Record<string, LucideIcon>> = {
  Synced: CircleCheck,
  'Synced, encrypted': LockKeyhole,
  'Machine-specific': Monitor,
}

// Guide text supports only inline code, emphasis and explicit links.
function Paragraph({ text }: { text: string }) {
  const parts = text.split(/(`[^`]+`|\*\*[^*]+\*\*|\[[^\]]+\]\((?:\/|https:\/\/|#)[^\s)]+\))/)
  return (
    <p>{parts.map((part, i) => {
      if (i % 2 === 0) return part
      if (part.startsWith('`')) {
        // Keep the two leading hyphens with the flag when a command wraps.
        const tokens = part.slice(1, -1).split(/(--[a-z][\w-]*)/g)
        return <code key={i}>{tokens.map((token, index) =>
          index % 2 ? <span className="cli-flag" key={index}>{token}</span> : token
        )}</code>
      }
      if (part.startsWith('**')) return <strong key={i}>{part.slice(2, -2)}</strong>
      const [label, target = ''] = part.slice(1, -1).split('](')
      if (target.startsWith('https://') || target.startsWith('#')) {
        return <a key={i} href={target}>{label}</a>
      }
      const [path, hash] = target.split('#')
      return <Link key={i} to={path} hash={hash}>{label}</Link>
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

function DownloadLink({ file }: { file: PythonFile }) {
  return (
    <a className="download" download={file} href={'/examples/' + file}>
      <Download size={16} aria-hidden="true" /> Download {file}
    </a>
  )
}

function MacInstaller({ release }: { release: MacRelease }) {
  return (
    <div className="mac-installer">
      <div className="mac-package">
        <a className="download" download={imageName(release)} href={imagePath(release)}>
          <Download size={18} aria-hidden="true" /> Download for Mac
        </a>
        <div>
          <strong>Apple silicon · macOS 15 or later</strong>
          <span>Version {release.version} ({release.build}) · {(release.size / 1_000_000).toFixed(1)} MB · DMG</span>
        </div>
      </div>
      <details>
        <summary>Verify the SHA-256 checksum</summary>
        <p>In Terminal, type <code>shasum -a 256</code> followed by a space. Drag the disk image into Terminal and press Return. If the first 64 characters differ from the checksum below, discard the file.</p>
        <code className="checksum">{release.sha256}</code>
      </details>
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
        <span><Terminal aria-hidden="true" size={15} />{example.language}{example.testAgent && ' · Test agent'}</span>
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

function MethodRow({ method, selected }: { method: Method, selected: boolean }) {
  const [open, setOpen] = useState(selected)
  const id = methodId(method.name)
  useEffect(() => {
    if (selected) setOpen(true)
  }, [selected])
  return (
    <details id={id} className="method" open={open} onToggle={event => setOpen(event.currentTarget.open)}>
      <summary>
        <ChevronRight size={16} aria-hidden="true" />
        <code>{method.name}</code>
        <span>{method.grant}</span>
        <span>{method.summary}</span>
      </summary>
      {open && <div>
        <dl>
          {([['Required', method.required], ['Optional', method.optional], ['Result', method.result]] as const)
            .map(([label, keys]) => (
              <div key={label}><dt>{label}</dt>
                <dd>{keys.length ? keys.map(key => <code key={key}>{key}</code>) : 'None'}</dd>
              </div>
            ))}
        </dl>
        <Snippet example={shell('lil-code api describe ' + method.name + ' --json')} />
        <a className="method-link" href={'#' + id}><Link2 size={14} aria-hidden="true" />Link to {method.name}</a>
      </div>}
    </details>
  )
}

type ArticleProps = { guide: Guide, query: string, setQuery: (value: string) => void, hash: string }
export function Article({ guide, query, setQuery, hash }: ArticleProps) {
  const count = guide.sections.reduce((total, section) => total + (section.methods?.length ?? 0), 0)
  return (
    <article aria-labelledby="title">
      {guide.path === '/what-syncs' && <img className="paired" src="/paired.svg" alt="" width="156" height="56" />}
      <div className="article-label">
        <span>{guide.group}</span>
        {guide.badge && <span className="preview">{guide.badge}</span>}
      </div>
      <h1 id="title">{guide.title}</h1>
      <p className="lead">{guide.lead}</p>
      {guide.path === '/api' && (
        <div className="method-filter">
          <Search size={17} aria-hidden="true" />
          <input type="search" aria-label="Filter methods" placeholder="Filter methods…"
            value={query} onChange={event => setQuery(event.target.value)}
            onKeyDown={event => { if (event.key === 'Escape') setQuery('') }} />
          <span role="status">{count} {count === 1 ? 'method' : 'methods'}</span>
          {query && <button aria-label="Clear filter" className="icon" onClick={() => setQuery('')}><X size={16} /></button>}
        </div>
      )}
      {guide.path === '/api' && !count && <p className="no-methods">No matching methods. Try “thread” or “projectId”.</p>}
      {guide.download && <DownloadLink file={guide.download} />}
      {guide.path === '/' && <img className="meadow" src="/meadow.svg" alt="" width="320" height="72" />}
      {guide.sections.map(section => (
        <section key={section.id} id={section.id} tabIndex={-1} aria-label={section.title}>
          {section.id !== 'overview' && <h2>{section.title}</h2>}
          {section.macRelease && <MacInstaller release={section.macRelease} />}
          {section.blocks.map((block, index) => {
            if (typeof block === 'string') {
              return <Paragraph key={index} text={block} />
            }
            if ('download' in block) return <DownloadLink key={index} file={block.download} />
            return 'rows' in block
              ? <Behaviors key={index} table={block} />
              : <Snippet key={index} example={block} />
          })}
          {section.methods && <div className="methods">
            {section.methods.map(method => (
              <MethodRow key={method.name} method={method} selected={hash === methodId(method.name)} />
            ))}
          </div>}
        </section>
      ))}
    </article>
  )
}
