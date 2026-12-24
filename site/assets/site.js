// The menu is open where there is room for it and closed on a phone.
const menu = document.querySelector('.menu details')
const isSmall = matchMedia('(max-width: 56.25rem)')
if (menu) {
  const setMenu = () => (menu.open = !isSmall.matches)
  setMenu()
  isSmall.addEventListener('change', setMenu)
}

// A button to copy every command.
for (const block of document.querySelectorAll('.code:is([data-lang="bash"], [data-lang="yaml"], [data-lang="nginx"])')) {
  const button = document.createElement('button')
  button.type = 'button'
  button.className = 'copy'
  button.textContent = 'Copy'
  button.onclick = async () => {
    await navigator.clipboard.writeText(block.querySelector('code').textContent)
    button.textContent = 'Copied'
    setTimeout(() => (button.textContent = 'Copy'), 1500)
  }
  block.append(button)
}

// The index at the right marks the place where the reader is.
const index = document.querySelector('.index')
const places = [...(index?.querySelectorAll('a[href^="#"]') ?? [])]
  .map((link) => ({ link, heading: document.getElementById(decodeURIComponent(link.hash.slice(1))) }))
  .filter(({ heading }) => heading)
let marked = null
const mark = () => {
  const line = innerHeight * 0.25
  const now = places.findLast(({ heading }) => heading.getBoundingClientRect().top < line) ?? places[0]
  if (!now || now.link === marked) return
  marked?.removeAttribute('aria-current')
  marked = now.link
  marked.setAttribute('aria-current', 'true')
  // Scrolls the index alone, never the page.
  const box = index.getBoundingClientRect()
  const at = marked.getBoundingClientRect()
  if (at.top < box.top + 60 || at.bottom > box.bottom - 60) index.scrollTop += at.top - box.top - box.height / 3
}
addEventListener('scroll', () => requestAnimationFrame(mark), { passive: true })
mark()

// The large index: a field that filters, and on a phone a button that opens it.
if (index?.classList.contains('big')) {
  const field = index.querySelector('input')
  const button = document.querySelector('.index-button')
  const plain = (text) => text.toLowerCase().replaceAll(/[\s_]/g, '')
  const filter = () => {
    const wanted = plain(field.value)
    let any = false
    for (const group of index.querySelectorAll('.group')) {
      const whole = plain(group.firstElementChild.textContent).includes(wanted)
      let some = whole
      for (const item of group.querySelectorAll('li')) {
        const text = plain(item.textContent + (item.dataset.names ?? ''))
        item.hidden = !whole && !text.includes(wanted)
        some ||= !item.hidden
      }
      group.hidden = !some
      any ||= some
    }
    index.querySelector('.empty').hidden = any
  }
  field.addEventListener('input', filter)
  const show = (open) => {
    index.classList.toggle('open', open)
    button.setAttribute('aria-expanded', open)
    button.textContent = open ? 'Close' : 'Index'
    document.body.style.overflow = open ? 'hidden' : ''
  }
  button.onclick = () => show(!index.classList.contains('open'))
  index.addEventListener('click', (event) => event.target.closest('a') && show(false))
  addEventListener('keydown', (event) => {
    if (event.key === 'Escape') show(false)
    if (event.key === '/' && !event.target.closest('input, textarea') && !isSmall.matches) {
      event.preventDefault()
      field.focus()
    }
  })
}
