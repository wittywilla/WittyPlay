// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

// A request from the module's screens (SettingsHost.request), sent with the method asked for. Renaming a save is a
// PATCH, and went out as a POST the server didn't answer when every method but GET, PUT and DELETE was sent as POST.

type Api = {
  get<T>(path: string): Promise<T>
  del<T>(path: string): Promise<T>
  put<T>(path: string, body?: unknown): Promise<T>
  patch<T>(path: string, body?: unknown): Promise<T>
  post<T>(path: string, body?: unknown): Promise<T>
}

export const requestVia = (api: Api) => <T>(method: string, path: string, body?: unknown): Promise<T> => {
  switch (method) {
    case 'GET': return api.get<T>(path)
    case 'DELETE': return api.del<T>(path)
    case 'PUT': return api.put<T>(path, body)
    case 'PATCH': return api.patch<T>(path, body)
    case 'POST': return api.post<T>(path, body)
  }
  return Promise.reject(new Error(`${method} isn't a method the module's screens send`))
}
