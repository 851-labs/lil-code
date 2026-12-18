import { useEffect, useRef, useState } from 'react'
import { Link } from '@tanstack/react-router'
import { ArrowLeft, ArrowRight, Menu, Moon, Search, Sun, X } from 'lucide-react'
import { guides, type Guide } from './guides'

function GuideLinks({ close }: { close?: () => void }) {
  return (
    <nav className="guide-links" aria-label="Documentation">
      {['Guides', 'Developers'].map(group => (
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
  const search = query.trim().toLowerCase()
  const results = guides.filter(guide => {
    const source = [guide.title, guide.lead, ...guide.sections.flatMap(section => [
      section.title, ...section.blocks.map(block => {
        if (typeof block === 'string') return block
        return 'rows' in block ? block.rows.flat().join(' ') : block.code
      }),
    ])].join(' ').toLowerCase()
    return search.split(/\s+/).every(term => source.includes(term))
  }).sort((a, b) => Number(b.title.toLowerCase().includes(search)) - Number(a.title.toLowerCase().includes(search)))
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
        {results.map(({ path, title, icon: Icon }) => (
          <Link key={path} to={path} onClick={close}><Icon aria-hidden="true" size={17} />{title}</Link>
        ))}
        {results.length === 0 && <p role="status">No guides found. Try “threads” or “sync”.</p>}
      </nav>
    </div>
  )
}

export function Header({ guide }: { guide: Guide }) {
  const [dark, setDark] = useState(document.documentElement.dataset.theme === 'dark')
  const [panel, setPanel] = useState<'menu' | 'search' | null>(null)
  const dialog = useRef<HTMLDialogElement>(null)
  const close = () => dialog.current?.close()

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
    if (panel) dialog.current?.showModal()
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
        onClose={() => setPanel(null)}
        onClick={event => { if (event.target === event.currentTarget) close() }}>
        {panel === 'menu' && (
          <div className="menu-panel">
            <button className="icon" aria-label="Close navigation" onClick={close}><X size={20} /></button>
            <GuideLinks close={close} />
            <Contents guide={guide} close={close} />
          </div>
        )}
        {panel === 'search' && <SearchGuides close={close} />}
      </dialog>
    </header>
  )
}

export function Sidebar() {
  return <div className="sidebar"><GuideLinks /></div>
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
