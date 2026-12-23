import type { MapLibreMap } from 'maplibre-gl'
import type { Mode } from '../api/contract.ts'
import { MODE_PATHS } from '../lib/mode-paths.ts'
import { SHARING_COLOR, SHARING_MODES } from '../lib/sharing.ts'

/** Images of the live layers, drawn at twice their size for sharp screens. */
const PIXEL_RATIO = 2
const EMPTY_COLOR = '#7B8494'

export function addMapImages(map: MapLibreMap) {
  const add = (name: string, size: number, draw: (context: CanvasRenderingContext2D) => void) => {
    const canvas = document.createElement('canvas')
    canvas.width = canvas.height = size * PIXEL_RATIO
    const context = canvas.getContext('2d')
    if (!context) return
    context.scale(PIXEL_RATIO, PIXEL_RATIO)
    draw(context)
    map.addImage(name, context.getImageData(0, 0, canvas.width, canvas.height), { pixelRatio: PIXEL_RATIO })
  }
  for (const mode of Object.keys(MODE_PATHS) as Mode[]) {
    add(`glyph-light-${mode}`, 14, (context) => drawGlyph({ context, mode, color: '#FFFFFF', size: 14 }))
    add(`glyph-dark-${mode}`, 14, (context) => drawGlyph({ context, mode, color: '#1D2433', size: 14 }))
  }
  for (const mode of SHARING_MODES) {
    for (const [name, color] of [['station', SHARING_COLOR], ['station-empty', EMPTY_COLOR]]) {
      add(`${name}-${mode}`, 26, (context) => {
        context.beginPath()
        context.roundRect(2, 2, 22, 22, 6)
        context.fillStyle = '#FFFFFF'
        context.fill()
        context.lineWidth = 2.5
        context.strokeStyle = color
        context.stroke()
        context.translate(5, 5)
        drawGlyph({ context, mode, color, size: 16 })
      })
    }
  }
  // Points north, outside the 9 px circle of the vehicle it is drawn around.
  add('heading', 40, (context) => {
    context.beginPath()
    context.moveTo(20, 2)
    context.lineTo(26, 11)
    context.lineTo(14, 11)
    context.closePath()
    context.fillStyle = '#1D2433'
    context.fill()
    context.lineWidth = 1.5
    context.lineJoin = 'round'
    context.strokeStyle = '#FFFFFF'
    context.stroke()
  })
}

function drawGlyph({ context, mode, color, size }: { context: CanvasRenderingContext2D; mode: Mode; color: string; size: number }) {
  context.save()
  context.scale(size / 24, size / 24)
  context.fillStyle = color
  context.fill(new Path2D(MODE_PATHS[mode]))
  context.restore()
}
