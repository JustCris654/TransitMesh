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

// The # next to a heading, and the name of a field, copy their address too.
for (const link of document.querySelectorAll('.anchor, .field')) {
  link.addEventListener('click', async () => {
    try {
      await navigator.clipboard.writeText(link.href)
    } catch {
      return // The address bar has it.
    }
    link.dataset.copied = 'Link copied'
    setTimeout(() => delete link.dataset.copied, 1500)
  })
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
  // `data-names` has the messages of an entry and their fields, `Message.field`.
  const inside = (item, wanted) =>
    (item.dataset.names ?? '').split(' ').filter((name) => wanted && plain(name.split('.').at(-1)).includes(wanted)).slice(0, 4)
  const filter = () => {
    const wanted = plain(field.value)
    let any = false
    for (const hit of index.querySelectorAll('.hit')) hit.remove()
    for (const group of index.querySelectorAll('.group')) {
      const whole = plain(group.firstElementChild.textContent).includes(wanted)
      let some = whole
      for (const item of group.querySelectorAll('li')) {
        const link = item.firstElementChild
        const own = plain(link.textContent).includes(wanted)
        const hits = own ? [] : inside(item, wanted)
        item.hidden = !wanted ? item.classList.contains('type') : !(own || hits.length || (whole && !item.classList.contains('type')))
        some ||= !item.hidden
        for (const name of hits) {
          const hit = document.createElement('a')
          hit.className = 'hit'
          hit.href = `${link.getAttribute('href').split('#')[0]}#${name}`
          hit.textContent = name.split('.').at(-1)
          item.append(hit)
        }
      }
      group.hidden = !some
      any ||= some
    }
    index.querySelector('.empty').hidden = any
  }
  field.addEventListener('input', filter)
  // On a phone the index opens in a dialog, which keeps the focus and gives it back.
  const dialog = document.createElement('dialog')
  dialog.setAttribute('aria-label', 'Index')
  const close = document.createElement('button')
  close.type = 'button'
  close.className = 'index-button'
  close.textContent = 'Close'
  close.autofocus = true // and not the field, which would bring up the keyboard
  close.onclick = () => dialog.close()
  const slot = document.createComment('index')
  index.before(slot)
  button.after(dialog)
  button.onclick = () => {
    dialog.append(index, close)
    dialog.showModal()
  }
  // The event comes later: by then the index may be open again.
  dialog.addEventListener('close', () => dialog.open || slot.after(index))
  isSmall.addEventListener('change', () => dialog.close())
  index.addEventListener('click', (event) => event.target.closest('a') && dialog.close())
  addEventListener('keydown', (event) => {
    if (event.key === '/' && !event.target.closest('input, textarea') && !isSmall.matches) {
      event.preventDefault()
      field.focus()
    }
  })
}

// An address from before the contract had several pages: the index knows the new one.
const followOld = () => {
  const id = location.hash.slice(1)
  if (!id || document.getElementById(decodeURIComponent(id))) return
  const link = [...document.querySelectorAll('.index.big a')].find((a) => a.hash === location.hash)
  if (link) location.replace(link.href)
}
followOld()
addEventListener('hashchange', followOld)
