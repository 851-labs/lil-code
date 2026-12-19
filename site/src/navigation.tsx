import { useEffect, useRef, useState } from 'react'
import { Link } from '@tanstack/react-router'
import { ArrowLeft, ArrowRight, Menu, Moon, Search, Sun, X } from 'lucide-react'
import { guides, type Guide } from './guides'
import { searchGuides } from './search'

const groups = [...new Set(guides.map(guide => guide.group))]

function GuideLinks({ close }: { close?: () => void }) {
  return (
    <nav className="guide-links" aria-label="Documentation">
      {groups.map(group => (
        <div key={group}>
          <h2>{group}</h2>
          {guides.filter(guide => guide.group === group).map(({ path, title, icon: Icon }) => (
            <Link key={path} to={path} onClick={close} activeOptions={{ exact: true, includeHash: false }}>
              <Icon size={17} aria-hidden="true" />{title}
            </Link>
          ))}
        </div>
      ))}
    </nav>
  )
}

function Contents({ guide, close }: { guide: Guide, close?: () => void }) {
  const [active, setActive] = useState('')
  useEffect(() => {
    function onScroll() {
      let current = guide.sections[0]?.id
      for (const { id } of guide.sections) {
        if ((document.getElementById(id)?.getBoundingClientRect().top ?? Infinity) <= 120) current = id
      }
      const bottom = window.scrollY + window.innerHeight >= document.documentElement.scrollHeight - 2
      if (bottom && window.scrollY > 0) current = guide.sections.at(-1)?.id
      // Short articles can have several headings at the same final scroll position.
      const target = location.hash.slice(1)
      const top = document.getElementById(target)?.getBoundingClientRect().top
      if (guide.sections.some(section => section.id === target) && top !== undefined && top >= 58 && (bottom || top < 180)) current = target
      setActive(current ?? '')
    }
    onScroll()
    window.addEventListener('scroll', onScroll, { passive: true })
    window.addEventListener('resize', onScroll)
    window.addEventListener('hashchange', onScroll)
    return () => {
      window.removeEventListener('scroll', onScroll)
      window.removeEventListener('resize', onScroll)
      window.removeEventListener('hashchange', onScroll)
    }
  }, [guide])

  if (!guide.sections.length) return null
  return (
    <nav className="contents" aria-label="On this page">
      <h2>On this page</h2>
      {guide.sections.map(({ id, title }) => (
        <a key={id} href={`#${id}`} aria-current={id === active ? 'location' : undefined}
          onClick={close}>{title}</a>
      ))}
    </nav>
  )
}

function SearchGuides({ close }: { close: () => void }) {
  const [query, setQuery] = useState('')
  const results = searchGuides(query)
  return (
    <div className="search-panel">
      <div className="search-input">
        <Search aria-hidden="true" size={19} />
        <input autoFocus type="search" aria-label="Search docs" placeholder="Search docs…"
          value={query} onChange={event => setQuery(event.target.value)}
          onKeyDown={event => {
            if (event.key === 'Escape') {
              event.preventDefault()
              close()
            }
            if (event.key === 'Enter') event.currentTarget.closest('dialog')?.querySelector('a')?.click()
          }} />
        <button className="icon" aria-label="Close search" onClick={close}><X size={18} /></button>
      </div>
      <nav className="results" aria-label="Search results">
        {results.map(({ path, title, icon: Icon, hash, detail }) => (
          <Link key={path + '#' + (hash ?? '')} to={path} hash={hash} onClick={close}>
            <Icon aria-hidden="true" size={17} />{title}{detail && <small>{detail}</small>}
          </Link>
        ))}
        {results.length === 0 && <p role="status">No guides found. Try “threads” or “sync”.</p>}
      </nav>
    </div>
  )
}

export function Header({ guide }: { guide: Guide }) {
  const [dark, setDark] = useState(document.documentElement.dataset.theme === 'dark')
  const [panel, setPanel] = useState<'menu' | 'contents' | 'search' | null>(null)
  const dialog = useRef<HTMLDialogElement>(null)
  function close() {
    // A second shortcut can arrive before the browser dispatches the close event.
    dialog.current?.close()
    setPanel(null)
  }

  useEffect(() => {
    function shortcut(event: KeyboardEvent) {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') {
        event.preventDefault()
        setPanel('search')
      }
    }
    window.addEventListener('keydown', shortcut)
    return () => window.removeEventListener('keydown', shortcut)
  }, [])
  useEffect(() => {
    if (panel && dialog.current) {
      if (!dialog.current.open) dialog.current.showModal()
      dialog.current.scrollTop = 0
    }
  }, [panel])

  function toggleTheme() {
    const theme = dark ? 'light' : 'dark'
    setDark(!dark)
    document.documentElement.dataset.theme = theme
    try { localStorage.setItem('theme', theme) } catch { /* Use the current tab only. */ }
  }

  return (
    <header className="topbar">
      <div>
        <button className="icon menu-button" onClick={() => setPanel('menu')} aria-label="Open navigation">
          <Menu size={21} />
        </button>
        <Link className="brand" to="/" aria-label="Lil Code Docs home">
          <img width="32" height="29" src="/cat.svg" alt="" />Lil Code<span>Docs</span>
        </Link>
        <button className="search-button" aria-label="Search docs" onClick={() => setPanel('search')}>
          <Search size={17} /><span>Search docs</span><kbd>{/Mac/.test(navigator.platform) ? '⌘' : 'Ctrl '}K</kbd>
        </button>
        <button className="icon theme" onClick={toggleTheme} aria-label={dark ? 'Use light theme' : 'Use dark theme'}>
          {dark ? <Sun size={19} /> : <Moon size={19} />}
        </button>
      </div>
      <dialog ref={dialog} aria-label={panel === 'search' ? 'Search docs' : 'Navigation'}
        className={panel === 'search' ? 'search-dialog' : 'menu-dialog'}
        onClose={event => { if (!event.currentTarget.open) setPanel(null) }}
        onClick={event => { if (event.target === event.currentTarget) close() }}>
        {(panel === 'menu' || panel === 'contents') && (
          <div className="menu-panel">
            <div className="menu-top">
              <button aria-pressed={panel === 'menu'} onClick={() => setPanel('menu')}>All guides</button>
              {guide.sections.length > 0 && (
                <button aria-pressed={panel === 'contents'} onClick={() => setPanel('contents')}>On this page</button>
              )}
              <button className="icon" aria-label="Close navigation" onClick={close}><X size={18} /></button>
            </div>
            {panel === 'menu' ? <GuideLinks close={close} /> : <Contents guide={guide} close={close} />}
          </div>
        )}
        {panel === 'search' && <SearchGuides close={close} />}
      </dialog>
    </header>
  )
}

export function Sidebar() {
  const sidebar = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const host = sidebar.current
    const active = host?.querySelector<HTMLElement>('[aria-current="page"]')
    if (!host || !active) return
    const { top, bottom } = active.getBoundingClientRect()
    const bounds = host.getBoundingClientRect()
    if (top < bounds.top || bottom > bounds.bottom) host.scrollTop += top - bounds.top - bounds.height / 2
  }, [])
  return <div ref={sidebar} className="sidebar"><GuideLinks /></div>
}

export function Outline({ guide }: { guide: Guide }) {
  return <div className="outline"><Contents guide={guide} /></div>
}

export function Pagination({ guide }: { guide: Guide }) {
  const index = guides.indexOf(guide)
  const prev = guides[index - 1]
  const next = guides[index + 1]
  return (
    <nav className="pagination" aria-label="Adjacent guides">
      {prev && <Link to={prev.path} rel="prev"><ArrowLeft aria-hidden="true" size={16} />{prev.title}</Link>}
      {next && <Link to={next.path} rel="next">{next.title}<ArrowRight aria-hidden="true" size={16} /></Link>}
    </nav>
  )
}
