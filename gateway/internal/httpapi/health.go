package httpapi

import (
	"encoding/json"
	"net/http"

	"agent-react/gateway/internal/config"
)

// ReadinessChecker returns per-dependency check results ("ok" or error message).
type ReadinessChecker func() map[string]string

type healthResponse struct {
	Status     string  `json:"status"`
	GitSHA     *string `json:"git_sha"`
	DeployedAt *string `json:"deployed_at"`
}

type readinessResponse struct {
	Status     string            `json:"status"`
	GitSHA     *string           `json:"git_sha"`
	DeployedAt *string           `json:"deployed_at"`
	Checks     map[string]string `json:"checks"`
}

// NewMux constructs the HTTP router preserving deploy-contract.md health probes.
func NewMux(cfg config.Config, checker ReadinessChecker) *http.ServeMux {
	mux := http.NewServeMux()
	mux.HandleFunc("/health", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodGet {
			w.WriteHeader(http.StatusMethodNotAllowed)
			return
		}
		w.Header().Set("Content-Type", "application/json")
		_ = json.NewEncoder(w).Encode(healthResponse{
			Status:     "ok",
			GitSHA:     cfg.GitSHA,
			DeployedAt: cfg.DeployedAt,
		})
	})

	mux.HandleFunc("/health/ready", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodGet {
			w.WriteHeader(http.StatusMethodNotAllowed)
			return
		}
		checks := map[string]string{}
		if checker != nil {
			checks = checker()
		}
		status := "ok"
		httpCode := http.StatusOK
		for _, v := range checks {
			if v != "ok" {
				status = "degraded"
				httpCode = http.StatusServiceUnavailable
				break
			}
		}
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(httpCode)
		_ = json.NewEncoder(w).Encode(readinessResponse{
			Status:     status,
			GitSHA:     cfg.GitSHA,
			DeployedAt: cfg.DeployedAt,
			Checks:     checks,
		})
	})
	return mux
}
