import { useCallback, useEffect, useState } from "react";
import type { CreateJobArgs, Job, JobDispatch } from "../global";

export interface UseJobsResult {
  jobs: Job[];
  loading: boolean;
  error: string | null;
  refresh: () => Promise<void>;
  create: (args: CreateJobArgs) => Promise<Job>;
  updateDispatch: (
    jobId: string,
    profileId: string,
    patch: Partial<JobDispatch>
  ) => Promise<void>;
  remove: (jobId: string) => Promise<void>;
  removeMany: (jobIds: string[]) => Promise<void>;
  clear: () => Promise<void>;
}

export function useJobs(): UseJobsResult {
  const [jobs, setJobs] = useState<Job[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      setJobs(await window.api.maestroListJobs());
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void refresh();
    const off = window.api.onMaestroJobsChanged(() => void refresh());
    return off;
  }, [refresh]);

  const create = useCallback(async (args: CreateJobArgs) => {
    const job = await window.api.maestroCreateJob(args);
    await refresh();
    return job;
  }, [refresh]);

  const updateDispatch = useCallback(
    async (jobId: string, profileId: string, patch: Partial<JobDispatch>) => {
      await window.api.maestroUpdateDispatch(jobId, profileId, patch);
      await refresh();
    },
    [refresh]
  );

  const remove = useCallback(async (jobId: string) => {
    await window.api.maestroDeleteJob(jobId);
    await refresh();
  }, [refresh]);

  const removeMany = useCallback(async (jobIds: string[]) => {
    if (jobIds.length === 0) return;
    await window.api.maestroDeleteJobs(jobIds);
    await refresh();
  }, [refresh]);

  const clear = useCallback(async () => {
    await window.api.maestroClearJobs();
    await refresh();
  }, [refresh]);

  return { jobs, loading, error, refresh, create, updateDispatch, remove, removeMany, clear };
}
