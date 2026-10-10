//! Пул рабочих потоков с приоритетной очередью задач.

use std::{
    cmp::Ordering,
    collections::BinaryHeap,
    sync::{
        Arc, Condvar, Mutex,
        mpsc::{self, Receiver, Sender},
    },
    thread::JoinHandle,
};

/// Фиксированный набор потоков, которые берут из общей очереди задачу с наименьшим приоритетом
/// (меньше — важнее) и отправляют результат обратно в главный поток.
pub struct TaskPool<J, R> {
    shared: Arc<Shared<J>>,
    results: Receiver<R>,
    workers: Vec<JoinHandle<()>>,
}

struct Shared<J> {
    queue: Mutex<Queue<J>>,
    available: Condvar,
}

struct Queue<J> {
    jobs: BinaryHeap<Entry<J>>,
    next_sequence: u64,
    shutdown: bool,
}

struct Entry<J> {
    priority: u32,
    /// Задачи с равным приоритетом выполняются в порядке постановки.
    sequence: u64,
    job: J,
}

impl<J> Entry<J> {
    fn key(&self) -> (u32, u64) {
        (self.priority, self.sequence)
    }
}

impl<J> PartialEq for Entry<J> {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

impl<J> Eq for Entry<J> {}

impl<J> PartialOrd for Entry<J> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<J> Ord for Entry<J> {
    // `BinaryHeap` — max-heap, поэтому сравнение обращено: наверху наименьший ключ.
    fn cmp(&self, other: &Self) -> Ordering {
        other.key().cmp(&self.key())
    }
}

/// Рабочие потоки уступают главному: когда они заняли все ядра, планировщик иначе
/// вытесняет главный поток посреди кадра — всплески времени кадра до 10 мс.
/// На macOS — класс QoS «utility» (может работать и на производительных ядрах).
fn lower_thread_priority() {
    #[cfg(target_os = "macos")]
    {
        const QOS_CLASS_UTILITY: u32 = 0x11;
        unsafe extern "C" {
            fn pthread_set_qos_class_self_np(qos_class: u32, relative_priority: i32) -> i32;
        }
        // SAFETY: функция меняет только класс QoS текущего потока.
        let result = unsafe { pthread_set_qos_class_self_np(QOS_CLASS_UTILITY, 0) };
        if result != 0 {
            tracing::warn!(result, "Не удалось понизить приоритет рабочего потока");
        }
    }
}

impl<J: Send + 'static, R: Send + 'static> TaskPool<J, R> {
    pub fn new(name: &str, threads: usize, run: impl Fn(J) -> R + Send + Sync + 'static) -> Self {
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue {
                jobs: BinaryHeap::new(),
                next_sequence: 0,
                shutdown: false,
            }),
            available: Condvar::new(),
        });
        let (sender, results) = mpsc::channel();
        let run = Arc::new(run);

        let workers = (0..threads.max(1))
            .map(|index| {
                let shared = shared.clone();
                let sender: Sender<R> = sender.clone();
                let run = run.clone();
                std::thread::Builder::new()
                    .name(format!("{name}-{index}"))
                    .spawn(move || {
                        lower_thread_priority();
                        worker_loop(&shared, &sender, &*run)
                    })
                    .expect("Не удалось запустить рабочий поток")
            })
            .collect();

        Self {
            shared,
            results,
            workers,
        }
    }

    pub fn thread_count(&self) -> usize {
        self.workers.len()
    }

    pub fn submit(&self, job: J, priority: u32) {
        let mut queue = self.lock();
        let sequence = queue.next_sequence;
        queue.next_sequence += 1;
        queue.jobs.push(Entry {
            priority,
            sequence,
            job,
        });
        drop(queue);
        self.shared.available.notify_one();
    }

    /// Пересчитывает приоритеты ожидающих задач. Задачи, для которых `priority` вернула `None`,
    /// отменяются. Уже выполняющиеся задачи не затрагиваются.
    pub fn reprioritize(&self, mut priority: impl FnMut(&J) -> Option<u32>) {
        let mut queue = self.lock();
        let jobs = std::mem::take(&mut queue.jobs);
        queue.jobs = jobs
            .into_iter()
            .filter_map(|mut entry| {
                entry.priority = priority(&entry.job)?;
                Some(entry)
            })
            .collect();
    }

    /// Готовый результат, если он есть. Не блокирует.
    pub fn try_recv(&self) -> Option<R> {
        self.results.try_recv().ok()
    }

    /// Ждёт результат не дольше `timeout`.
    pub fn recv_timeout(&self, timeout: std::time::Duration) -> Option<R> {
        self.results.recv_timeout(timeout).ok()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Queue<J>> {
        self.shared
            .queue
            .lock()
            .expect("Очередь задач повреждена паникой")
    }
}

impl<J, R> Drop for TaskPool<J, R> {
    fn drop(&mut self) {
        if let Ok(mut queue) = self.shared.queue.lock() {
            queue.shutdown = true;
            queue.jobs.clear();
        }
        self.shared.available.notify_all();
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

fn worker_loop<J, R>(shared: &Shared<J>, results: &Sender<R>, run: &dyn Fn(J) -> R) {
    loop {
        let job = {
            let Ok(mut queue) = shared.queue.lock() else {
                return;
            };
            loop {
                if queue.shutdown {
                    return;
                }
                if let Some(entry) = queue.jobs.pop() {
                    break entry.job;
                }
                queue = match shared.available.wait(queue) {
                    Ok(queue) => queue,
                    Err(_) => return,
                };
            }
        };

        if results.send(run(job)).is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{sync::mpsc, time::Duration};

    use super::*;

    const TIMEOUT: Duration = Duration::from_secs(5);

    #[test]
    fn runs_all_jobs() {
        let pool = TaskPool::new("test", 4, |x: u32| x * 2);
        for x in 0..100 {
            pool.submit(x, 0);
        }
        let mut results: Vec<_> = (0..100)
            .map(|_| pool.recv_timeout(TIMEOUT).unwrap())
            .collect();
        results.sort();
        assert_eq!(results, (0..100).map(|x| x * 2).collect::<Vec<_>>());
    }

    /// Пул из одного потока, первая задача которого ждёт сигнала, — пока она ждёт,
    /// остальные задачи копятся в очереди и порядок их выполнения определяется приоритетом.
    fn gated_pool() -> (TaskPool<u32, u32>, mpsc::Sender<()>) {
        let (open, gate) = mpsc::channel::<()>();
        let gate = Mutex::new(gate);
        let pool = TaskPool::new("test", 1, move |x: u32| {
            if x == 0 {
                gate.lock().unwrap().recv().unwrap();
            }
            x
        });
        pool.submit(0, 0);
        (pool, open)
    }

    #[test]
    fn lower_priority_value_runs_first() {
        let (pool, open) = gated_pool();
        pool.submit(5, 5);
        pool.submit(1, 1);
        pool.submit(3, 3);
        open.send(()).unwrap();

        let order: Vec<_> = (0..4)
            .map(|_| pool.recv_timeout(TIMEOUT).unwrap())
            .collect();
        assert_eq!(order, [0, 1, 3, 5]);
    }

    #[test]
    fn reprioritize_reorders_and_cancels() {
        let (pool, open) = gated_pool();
        for x in [1, 2, 3] {
            pool.submit(x, x);
        }
        // 3 становится важнее всех, 2 отменяется.
        pool.reprioritize(|&x| match x {
            2 => None,
            3 => Some(0),
            other => Some(other),
        });
        open.send(()).unwrap();

        let order: Vec<_> = (0..3)
            .map(|_| pool.recv_timeout(TIMEOUT).unwrap())
            .collect();
        assert_eq!(order, [0, 3, 1]);
        assert!(pool.recv_timeout(Duration::from_millis(100)).is_none());
    }
}
