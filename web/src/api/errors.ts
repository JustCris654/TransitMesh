import { formatDate } from '../lib/format.ts'
import type { Validity } from '../lib/feeds.ts'
import type { ErrorBody, ErrorCode } from './contract.ts'

/** Contract error codes plus the client-side failures that have no response body. */
export type ClientErrorCode = ErrorCode | 'network' | 'bad_response'

export interface ApiError extends Error {
  name: 'ApiError'
  code: ClientErrorCode
  /** HTTP status, `null` when no response arrived. */
  status: number | null
}

export interface ErrorDescription {
  /** What went wrong, in Italian. */
  title: string
  /** What the user can do about it, in Italian. */
  hint: string | null
  /** Raw (English) server or client message, for the collapsed technical details. */
  technical: string | null
  /** Whether sending the same request again can succeed. */
  isRetryable: boolean
}

const ERROR_CODES: readonly string[] = [
  'invalid_request',
  'unauthorized',
  'not_found',
  'conflict',
  'payload_too_large',
  'outside_coverage',
  'date_out_of_range',
  'not_ready',
  'graph_unavailable',
  'internal',
] satisfies ErrorCode[]

const ERROR_TEXTS: Record<ClientErrorCode, { title: string; hint: string | null; isRetryable: boolean }> = {
  invalid_request: {
    title: 'Richiesta non valida.',
    hint: 'Controlla partenza, arrivo e orario, poi cerca di nuovo.',
    isRetryable: false,
  },
  unauthorized: { title: 'Accesso non autorizzato.', hint: null, isRetryable: false },
  not_found: { title: 'Servizio non trovato.', hint: "L'indirizzo del server non sembra corretto.", isRetryable: false },
  conflict: { title: 'Conflitto nella richiesta.', hint: null, isRetryable: false },
  payload_too_large: { title: 'Richiesta troppo grande.', hint: null, isRetryable: false },
  outside_coverage: {
    title: "Partenza o arrivo fuori dall'area coperta.",
    hint: 'Sposta il punto vicino a una strada percorribile a piedi (entro 500 m circa).',
    isRetryable: false,
  },
  date_out_of_range: {
    title: "La data scelta è fuori dal periodo di validità dell'orario.",
    hint: 'Scegli una data più vicina a oggi.',
    isRetryable: false,
  },
  not_ready: { title: 'Il servizio si sta avviando.', hint: 'Riprova tra qualche secondo.', isRetryable: true },
  graph_unavailable: {
    title: 'Orari del trasporto pubblico non disponibili al momento.',
    hint: 'Il servizio orari non risponde. Riprova tra poco.',
    isRetryable: true,
  },
  internal: { title: 'Errore interno del server.', hint: 'Riprova; se il problema continua, segnalalo.', isRetryable: true },
  network: {
    title: 'Impossibile contattare il server.',
    hint: 'Controlla la connessione e che il servizio sia avviato, poi riprova.',
    isRetryable: true,
  },
  bad_response: { title: 'Risposta del server non valida.', hint: 'Riprova tra poco.', isRetryable: true },
}

export function createApiError({
  code,
  message,
  status,
}: {
  code: ClientErrorCode
  message: string
  status: number | null
}): ApiError {
  return Object.assign(new Error(message), { name: 'ApiError' as const, code, status })
}

export function isApiError(value: unknown): value is ApiError {
  return value instanceof Error && value.name === 'ApiError' && 'code' in value
}

/** Type guard for the contract's error body (`{"error": {"code", "message"}}`). */
export function isErrorBody(value: unknown): value is ErrorBody {
  if (typeof value !== 'object' || value === null || !('error' in value)) return false
  const { error } = value as { error: unknown }
  if (typeof error !== 'object' || error === null) return false
  const { code, message } = error as { code?: unknown; message?: unknown }
  return typeof code === 'string' && ERROR_CODES.includes(code) && typeof message === 'string'
}

/**
 * User-facing Italian text for a failed call. `validity` (from `/info`) lets
 * `date_out_of_range` name the dates that do have a timetable.
 */
export function describeError({ error, validity = null }: { error: unknown; validity?: Validity | null }): ErrorDescription {
  if (!isApiError(error))
    return {
      title: 'Errore inatteso.',
      hint: 'Riprova tra poco.',
      technical: error instanceof Error ? error.message : null,
      isRetryable: true,
    }
  const texts = ERROR_TEXTS[error.code]
  const description: ErrorDescription = { ...texts, technical: error.message ? `${error.code}: ${error.message}` : error.code }
  if (error.code === 'outside_coverage') return { ...description, title: getCoverageTitle(error.message) }
  if (error.code === 'date_out_of_range' && validity)
    return { ...description, hint: `Orari disponibili dal ${formatDate(validity.from)} al ${formatDate(validity.to)}.` }
  return description
}

/** The core's message starts with `origin` or `destination` (`Planner::snap_request_point`). */
function getCoverageTitle(message: string) {
  if (/^origin\b/i.test(message)) return "La partenza è fuori dall'area coperta."
  if (/^destination\b/i.test(message)) return "L'arrivo è fuori dall'area coperta."
  return ERROR_TEXTS.outside_coverage.title
}
