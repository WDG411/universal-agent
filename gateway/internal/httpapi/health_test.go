package httpapi

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"testing"

	"agent-react/gateway/internal/config"
)

func TestHealthAndReadinessEndpoints(t *testing.T) {
	sha := "abc1234"
	cfg := config.Config{GitSHA: &sha}

	mux := NewMux(cfg, func() map[string]string {
		return map[string]string{
			"postgres": "ok",
			"redis":    "ok",
			"minio":    "ok",
			"milvus":   "ok",
			"rabbitmq": "ok",
		}
	})

	rec := httptest.NewRecorder()
	mux.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/health", nil))
	if rec.Code != http.StatusOK {
		t.Fatalf("expected 200 for /health, got %d", rec.Code)
	}
	var h healthResponse
	if err := json.Unmarshal(rec.Body.Bytes(), &h); err != nil {
		t.Fatalf("decode /health: %v", err)
	}
	if h.Status != "ok" || h.GitSHA == nil || *h.GitSHA != "abc1234" {
		t.Fatalf("unexpected /health payload: %+v", h)
	}

	recReady := httptest.NewRecorder()
	mux.ServeHTTP(recReady, httptest.NewRequest(http.MethodGet, "/health/ready", nil))
	if recReady.Code != http.StatusOK {
		t.Fatalf("expected 200 for /health/ready, got %d", recReady.Code)
	}

	degradedMux := NewMux(cfg, func() map[string]string {
		return map[string]string{"postgres": "ok", "redis": "connection refused"}
	})
	recDeg := httptest.NewRecorder()
	degradedMux.ServeHTTP(recDeg, httptest.NewRequest(http.MethodGet, "/health/ready", nil))
	if recDeg.Code != http.StatusServiceUnavailable {
		t.Fatalf("expected 503 when degraded, got %d", recDeg.Code)
	}
}
