package api

import (
	"encoding/json"
	"errors"
	"net/http"

	"aicut/server/internal/accounts"
	"aicut/server/internal/billing"
	"aicut/server/internal/tasks"
)

// GET /v1/account
func (s *Server) account(w http.ResponseWriter, r *http.Request, u accounts.User) {
	free, err := s.Bill.FreeLeft(r.Context(), u.ID)
	if err != nil {
		s.internal(w, err)
		return
	}
	out := map[string]any{"name": u.Name, "plan": u.Plan, "credits": u.Credits, "frozen": u.Frozen, "free_left": free}
	if u.PlanExpires != nil {
		out["plan_expires"] = u.PlanExpires.Format("2006-01-02")
	}
	writeJSON(w, http.StatusOK, out)
}

type priceJSON struct {
	billing.Item
	Price    float64  `json:"price"`
	FreeLeft *float64 `json:"free_left,omitempty"`
}

// GET /v1/pricing — the client quotes from this; never hard-coded on the client.
func (s *Server) pricing(w http.ResponseWriter, r *http.Request, u accounts.User) {
	items, err := s.Bill.Items(r.Context())
	if err != nil {
		s.internal(w, err)
		return
	}
	free, err := s.Bill.FreeLeft(r.Context(), u.ID)
	if err != nil {
		s.internal(w, err)
		return
	}
	out := make([]priceJSON, 0, len(items))
	for _, it := range items {
		p := priceJSON{Item: it, Price: it.Price()}
		if n, ok := free[it.Code]; ok {
			p.FreeLeft = &n
		}
		out = append(out, p)
	}
	writeJSON(w, http.StatusOK, map[string]any{
		"credit_yuan": billing.GetSetting(r.Context(), s.DB, "credit_yuan", 0.1),
		"items":       out,
	})
}

// taskJSON keeps the fields the client already reads (task_id, status, progress, result_url, error,
// credits_used) and adds the task's own result fields at the top level.
func taskJSON(t *tasks.Task) map[string]any {
	m := map[string]any{}
	if t.Status == tasks.Succeeded && len(t.Result) > 0 {
		var res map[string]any
		if json.Unmarshal(t.Result, &res) == nil {
			for k, v := range res {
				m[k] = v
			}
		}
	}
	m["task_id"] = t.ID
	m["kind"] = t.Kind
	m["status"] = t.Status
	m["progress"] = t.Progress
	m["credits_estimated"] = t.CreditsFrozen
	m["credits_used"] = t.CreditsUsed
	if t.Error != "" {
		m["error"] = t.Error
	}
	if t.CancelRequested && t.Status == tasks.Running {
		m["canceling"] = true
	}
	return m
}

// GET /v1/tasks/{id}
func (s *Server) taskGet(w http.ResponseWriter, r *http.Request, u accounts.User) {
	t, err := s.Queue.Get(r.Context(), u.ID, r.PathValue("id"))
	if errors.Is(err, tasks.ErrNotFound) {
		writeErr(w, http.StatusNotFound, "not_found", "没有这个任务")
		return
	}
	if err != nil {
		s.internal(w, err)
		return
	}
	writeJSON(w, http.StatusOK, taskJSON(t))
}

// POST /v1/tasks/{id}/cancel
func (s *Server) taskCancel(w http.ResponseWriter, r *http.Request, u accounts.User) {
	t, err := s.Queue.Cancel(r.Context(), u.ID, r.PathValue("id"))
	if errors.Is(err, tasks.ErrNotFound) {
		writeErr(w, http.StatusNotFound, "not_found", "没有这个任务")
		return
	}
	if err != nil {
		s.internal(w, err)
		return
	}
	writeJSON(w, http.StatusOK, taskJSON(t))
}
