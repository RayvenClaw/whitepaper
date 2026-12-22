package at.linuxio.whitepaper;

import android.app.job.JobParameters;
import android.app.job.JobService;

/** Work Android starts when its conditions are met, also while the app is closed. */
public final class SyncJob extends JobService {
    @Override
    public boolean onStartJob(JobParameters p) {
        Bridge.init(this);
        new Thread(() -> {
            boolean left = Bridge.run();
            // periodic jobs come back by themselves
            jobFinished(p, left && p.getJobId() == Bridge.JOB_SEND);
        }).start();
        return true;
    }

    @Override
    public boolean onStopJob(JobParameters p) {
        Bridge.stop();
        return p.getJobId() == Bridge.JOB_SEND;
    }
}
